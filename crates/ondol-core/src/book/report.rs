//! 일관성 점검 리포트에 보내는 글 (D-327).
//!
//! 지금까지는 회차 요약을 모두 보냈다 — 긴 책은 모델의 창을 넘었고, 무엇이 잘렸는지 아무도 몰랐다.
//! 이제 모델의 창에 드는 만큼만 담고, 담지 못한 것의 수와 이름을 함께 돌려준다. 캐논을 먼저 담고(넘치면 나중에
//! 적은 것부터 뺀다), 남은 자리에 요약을 최근 것부터 담는다. 집필용 글자 상한은 쓰지 않는다 — 점검은 전체를 보는 일이다.

use serde::{Deserialize, Serialize};

use super::estimate::Reads;
use super::{build_report_prompt, summary_or_excerpt, with_lang, PromptBible, EXCERPT_SOURCE_SQL};
use crate::ai::Preset;
use crate::domain::ai_cost::estimate_tokens;

/// 담지 못한 회차.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct OmittedEpisode {
    pub no: usize,
    pub title: String,
}

/// 리포트가 읽지 못한 자료. `book_reports.omitted` 에 이 모양 그대로 남긴다.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ReportOmitted {
    pub canon: usize,
    pub summaries: usize,
    pub episodes: Vec<OmittedEpisode>,
}

pub(crate) struct ReportRequest {
    pub system: String,
    pub user: String,
    pub omitted: ReportOmitted,
    pub reads: Reads,
}

/// 목차 한 줄 — 장 제목이거나, 요약이 있는 절이다.
enum Line {
    Chapter(String),
    Section { no: usize, title: String, text: String },
}

/// 점검 요청을 조립한다. 설정 자료는 [`PromptBible`] 만 거친다 — 숨긴 것은 들어가지 않는다.
pub(crate) async fn report_request(
    pool: &sqlx::PgPool,
    project_id: i64,
    writing_lang: &str,
    preset: &Preset,
) -> Result<ReportRequest, sqlx::Error> {
    let bible = PromptBible::load(pool, project_id).await?;
    let nodes: Vec<(String, String, String, String)> = sqlx::query_as(&format!(
        "SELECT n.kind, n.title, n.summary, {EXCERPT_SOURCE_SQL} FROM book_nodes n WHERE n.project_id=$1 ORDER BY n.order_index"
    ))
    .bind(project_id)
    .fetch_all(pool)
    .await?;
    let mut lines = Vec::new();
    let mut no = 0;
    for (kind, title, summary, content) in &nodes {
        let title = title.trim().to_string();
        if kind == "chapter" {
            lines.push(Line::Chapter(format!("\n# {title}\n")));
            continue;
        }
        no += usize::from(kind == "section");
        let summary = summary_or_excerpt(summary, content);
        if !summary.is_empty() {
            let text = format!("- {title}: {summary}\n");
            lines.push(Line::Section { no, title, text });
        }
    }

    let (characters, threads) = (bible.character_notes(), bible.open_threads());
    // 캐논과 요약을 뺀 나머지 글. 캐논이 있으면 그 머리말까지 넣어 센다.
    let header = if bible.canon().is_empty() { Vec::new() } else { vec![String::new()] };
    let bare = {
        let (system, user) = build_report_prompt(&header, &characters, &threads, "");
        estimate_tokens(&with_lang(system, writing_lang)).high + estimate_tokens(&user).high
    };
    let room = free_room(preset, bare);
    // 가장 최근 회차는 넘치더라도 담으므로 그 자리를 먼저 남긴다.
    let last = lines.iter().rev().find_map(|l| if let Line::Section { text, .. } = l { Some(estimate_tokens(text).high) } else { None });
    let (canon, used) = fit_canon(bible.canon(), room - last.unwrap_or(0));
    let (outline, dropped) = fit_outline(&lines, (room - used).max(0));

    let (system, user) = build_report_prompt(canon, &characters, &threads, &outline);
    let summaries = lines.iter().filter(|l| matches!(l, Line::Section { .. })).count();
    Ok(ReportRequest {
        system: with_lang(system, writing_lang), // D-094
        user,
        reads: Reads { summaries: summaries - dropped.len(), characters: characters.len(), canon: canon.len(), threads: threads.len(), ..Reads::default() },
        omitted: ReportOmitted { canon: bible.canon().len() - canon.len(), summaries: dropped.len(), episodes: dropped },
    })
}

/// 캐논을 앞에서부터 `room` 토큰만큼 담는다. 넘치면 나중에 적은 것부터 빠진다. 담은 것과 그 토큰을 돌려준다.
fn fit_canon(canon: &[String], room: i64) -> (&[String], i64) {
    let mut used = 0;
    for (i, c) in canon.iter().enumerate() {
        let next = used + estimate_tokens(&format!("- {}\n", c.trim())).high;
        if next > room {
            return (&canon[..i], used);
        }
        used = next;
    }
    (canon, used)
}

/// 캐논과 회차 요약에 쓸 수 있는 토큰 — 모델의 창에서 답할 자리와 나머지 글을 뺀 것. 답할 자리는 창의 절반까지만 잡는다.
fn free_room(preset: &Preset, bare: i64) -> i64 {
    let window = preset.context_window.max(0);
    (window - i64::from(preset.max_tokens()).min(window / 2) - bare).max(0)
}

/// 최근 회차부터 `room` 토큰만큼 담는다. 가장 최근 하나는 넘치더라도 담는다 — 빈 목차로 점검할 수는 없다.
fn fit_outline(lines: &[Line], room: i64) -> (String, Vec<OmittedEpisode>) {
    let mut used = 0;
    let mut first_kept = lines.len();
    let mut kept_any = false;
    for (i, line) in lines.iter().enumerate().rev() {
        let (text, section) = match line {
            Line::Chapter(text) => (text, false),
            Line::Section { text, .. } => (text, true),
        };
        used += estimate_tokens(text).high;
        if used > room && kept_any && section {
            break;
        }
        kept_any |= section;
        first_kept = i;
    }
    // 앞쪽이 잘렸으면 남은 첫 회차가 어느 장의 것인지는 알려 준다.
    let heading = lines[..first_kept].iter().rev().find_map(|l| match l {
        Line::Chapter(text) => Some(text.as_str()),
        Line::Section { .. } => None,
    });
    let mut outline = match lines.get(first_kept) {
        Some(Line::Section { .. }) => heading.unwrap_or_default().to_string(),
        _ => String::new(),
    };
    for line in &lines[first_kept..] {
        match line {
            Line::Chapter(text) | Line::Section { text, .. } => outline.push_str(text),
        }
    }
    let dropped = lines[..first_kept]
        .iter()
        .filter_map(|l| match l {
            Line::Section { no, title, .. } => Some(OmittedEpisode { no: *no, title: title.clone() }),
            Line::Chapter(_) => None,
        })
        .collect();
    (outline, dropped)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book(chapters: usize, sections: usize) -> Vec<Line> {
        let mut out = Vec::new();
        let mut no = 0;
        for c in 1..=chapters {
            out.push(Line::Chapter(format!("\n# {c}장\n")));
            for _ in 0..sections {
                no += 1;
                out.push(Line::Section { no, title: format!("{no}절"), text: format!("- {no}절: {}\n", "가".repeat(100)) });
            }
        }
        out
    }

    #[test]
    fn outline_drops_only_the_earliest_and_names_them() {
        let lines = book(4, 5);
        let whole: i64 = 20 * 200;
        assert_eq!(fit_outline(&lines, whole).1, vec![]);
        assert_eq!(fit_outline(&[], 0), (String::new(), vec![]));
        let mut last = 0;
        for room in (0..whole).step_by(37) {
            let (outline, dropped) = fit_outline(&lines, room);
            let kept = outline.matches("절: ").count();
            assert_eq!(kept + dropped.len(), 20, "{room}: 남긴 것과 뺀 것의 합은 전부다");
            assert_eq!(dropped.iter().map(|e| e.no).collect::<Vec<_>>(), (1..=dropped.len()).collect::<Vec<_>>(), "{room}: 앞쪽부터 뺀다");
            assert!(kept >= 1 && kept >= last, "{room}: 자리가 늘면 줄지 않는다");
            assert!(kept == 1 || estimate_tokens(&outline).high <= room + 30, "{room}: 자리를 넘지 않는다(장 제목 한 줄 여유)");
            assert!(outline.trim_start().starts_with('#'), "{room}: 남은 첫 회차의 장 제목이 있다");
            last = kept;
        }
    }

    #[test]
    fn canon_is_kept_whole_until_the_room_is_exactly_full() {
        // 한 줄 = "- " + 글자 + 줄바꿈. 한글은 글자당 1.5, 나머지는 0.5 토큰(올림).
        let canon: Vec<String> = [100, 100, 100].map(|n| "가".repeat(n)).to_vec();
        let line = estimate_tokens(&format!("- {}\n", canon[0])).high;
        assert_eq!(fit_canon(&canon, line * 3), (&canon[..], line * 3), "딱 들어가면 전부");
        assert_eq!(fit_canon(&canon, line * 3 - 1), (&canon[..2], line * 2), "토큰 하나 모자라면 마지막 하나가 빠진다");
        // 자리는 그대로인데 한 글자 길어진 경우.
        let mut longer = canon.clone();
        longer[2].push('가');
        assert_eq!(fit_canon(&longer, line * 3).0.len(), 2, "한 글자 넘치면 마지막 하나가 빠진다");
        // 가운데가 넘치면 뒤의 짧은 것도 담지 않는다 — "나중에 적은 것부터 뺐다"가 사실이어야 한다.
        let mixed = vec!["가".into(), "나".repeat(500), "다".into()];
        assert_eq!(fit_canon(&mixed, 50).0, &mixed[..1]);
        for room in [i64::MIN / 2, -1, 0, line - 1] {
            assert_eq!(fit_canon(&canon, room), (&canon[..0], 0), "{room}");
        }
        assert_eq!(fit_canon(&[], 10).1, 0);
    }

    #[test]
    fn free_room_never_goes_negative() {
        let preset = |window, output| Preset {
            provider: "openai_compat".into(), model: "m".into(), base_url: String::new(), api_key: String::new(),
            context_window: window, limit_output: true, output_tokens: output,
        };
        for window in [-1, 0, 1, 100, 8_000, 1_000_000] {
            for output in [-1, 0, 1, 4_000, i64::from(u32::MAX)] {
                for bare in [0, 500, 10_000_000] {
                    let room = free_room(&preset(window, output), bare);
                    assert!((0..=window.max(0)).contains(&room), "{window} {output} {bare}: {room}");
                }
            }
        }
        assert_eq!(free_room(&preset(8_000, 2_000), 1_000), 5_000);
        assert_eq!(free_room(&preset(8_000, 100_000), 1_000), 3_000, "답할 자리는 창의 절반까지");
    }
}
