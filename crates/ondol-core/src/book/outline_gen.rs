//! 목차 AI 생성 (D-109) — 핸들러에서 워커로 옮긴 생성 코어.
//!
//! 목차 생성은 책 전체 구조를 한 번의 LLM 호출로 만드는 **가장 긴 호출**이라
//! HTTP 요청 안에서 돌리면 브라우저/프록시 타임아웃에 걸리기 쉽다. 핸들러는
//! `book_jobs(kind='outline')`에 잡만 적재하고(파라미터는 directive에 JSON),
//! 워커가 이 모듈의 [`generate_outline`]을 호출해 목차를 교체한다.

use super::{studio_preset, with_lang};
use crate::AppState;

/// 목차 생성 파라미터 — 잡 `directive`에 JSON으로 저장/복원된다.
/// 전부 Option: 비우면 목표 분량(target_chars) 기준 자동 산정.
#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct OutlineGenParams {
    /// 권 수(D-108) — 지정 시 생성된 장들을 균등 분할해 권 구분자를 꽂는다.
    #[serde(default)]
    pub parts: Option<i64>,
    /// 장 수(비우면 자동)
    #[serde(default)]
    pub chapters: Option<i64>,
    /// 장당 절 수(비우면 자동)
    #[serde(default)]
    pub sections_per: Option<i64>,
    /// 절당 목표 글자수(기본 2000)
    #[serde(default)]
    pub chars_per: Option<i64>,
    /// 잡을 넣을 때 글이 있던 절들 — 교체 직전에 다시 견준다 (D-316). 이 기록이 없는 잡(배포 전에
    /// 넣은 것)은 견주지 않는다.
    #[serde(default)]
    pub manuscript: Option<Vec<SectionStamp>>,
}

/// 글이 있는 절의 판 — 본문, 초안, 버전 이력 중 하나라도 새로 저장되면 달라진다.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, sqlx::FromRow)]
pub struct SectionStamp {
    pub id: i64,
    content_version: i64,
    /// 0 = 초안 없음.
    draft_version: i64,
    /// 충돌로 거절된 글은 버전 이력에만 있다. 0 = 이력 없음.
    revision_id: i64,
    /// 지금 읽을 글(본문이나 초안)이 있다 — 지울지 물을 때 세는 절이다.
    pub written: bool,
}

/// 목차를 바꾸면 사라질 글이 있는 절들.
pub async fn manuscript_stamps(db: impl sqlx::PgExecutor<'_>, project_id: i64) -> sqlx::Result<Vec<SectionStamp>> {
    sqlx::query_as(
        "SELECT * FROM (
             SELECT n.id, n.content_version, COALESCE(d.draft_version, 0) AS draft_version,
                    COALESCE((SELECT MAX(r.id) FROM book_node_revisions r WHERE r.node_id = n.id), 0) AS revision_id,
                    (n.char_count > 0 OR n.content <> '' OR d.node_id IS NOT NULL) AS written
               FROM book_nodes n LEFT JOIN book_node_drafts d ON d.node_id = n.id
              WHERE n.project_id=$1 AND n.kind='section') s
          WHERE written OR revision_id > 0 ORDER BY id",
    )
    .bind(project_id)
    .fetch_all(db)
    .await
}

/// 잡을 넣은 뒤 저장된 글이 있는가. 사라진 절은 사용자가 지운 것이라 세지 않는다.
fn saved_since(params: &OutlineGenParams, now: &[SectionStamp]) -> bool {
    params.manuscript.as_ref().is_some_and(|before| now.iter().any(|s| !before.contains(s)))
}

/// [`OutlineOutcome::ManuscriptChanged`] 로 닫은 잡의 `last_error` — 문구 키다.
pub const OUTLINE_MANUSCRIPT_CHANGED: &str = "st.banner.gen_manuscript_changed";

/// 목차 잡의 결과.
#[derive(Debug, PartialEq, Eq)]
pub enum OutlineOutcome {
    Replaced,
    /// 응답을 기다리는 사이 "종료"로 잡이 사라졌다.
    Stopped,
    /// 잡을 넣은 뒤 저장된 글이 있어 바꾸지 않았다. 다시 해도 같으므로 재시도하지 않는다.
    ManuscriptChanged,
}

/// LLM 응답에서 코드펜스(```json …```)를 벗겨 순수 JSON만 남긴다. (outline·bible 공용)
pub fn extract_json(s: &str) -> &str {
    let t = s.trim();
    let t = t.strip_prefix("```json").or_else(|| t.strip_prefix("```")).unwrap_or(t);
    let t = t.trim().trim_end_matches("```").trim();
    // 앞뒤에 설명 글이나 코드 울타리가 붙어 와도 첫 여는 괄호부터 그 짝의 마지막 닫는 괄호까지만 본다.
    let Some(start) = t.find(['{', '[']) else { return t };
    let close = if t.as_bytes()[start] == b'{' { '}' } else { ']' };
    match t.rfind(close) {
        Some(end) if end > start => &t[start..=end],
        _ => t,
    }
}

#[derive(serde::Deserialize)]
pub(crate) struct OutlineJson {
    #[serde(default)]
    pub(crate) chapters: Vec<OutlineChapter>,
}
#[derive(serde::Deserialize)]
pub(crate) struct OutlineChapter {
    #[serde(default)]
    pub(crate) title: String,
    #[serde(default)]
    pub(crate) sections: Vec<OutlineSection>,
}
#[derive(serde::Deserialize)]
pub(crate) struct OutlineSection {
    #[serde(default)]
    pub(crate) title: String,
    #[serde(default)]
    pub(crate) brief: String,
}

/// 객체에서 후보 키들 중 첫 비어있지 않은 문자열을 꺼낸다.
fn json_str(o: &serde_json::Map<String, serde_json::Value>, keys: &[&str]) -> String {
    for k in keys {
        if let Some(s) = o.get(*k).and_then(|x| x.as_str()) {
            if !s.trim().is_empty() {
                return s.trim().to_string();
            }
        }
    }
    String::new()
}
/// 객체에서 후보 키들 중 첫 배열을 꺼낸다.
fn json_arr<'a>(
    o: &'a serde_json::Map<String, serde_json::Value>,
    keys: &[&str],
) -> Option<&'a Vec<serde_json::Value>> {
    keys.iter().find_map(|k| o.get(*k).and_then(|x| x.as_array()))
}

/// 목차 응답을 관대하게 파싱한다(D-070): 추론형/타 모델이 우리 스키마를 안 지켜도 복구.
/// ① 먼저 엄격 파싱(로컬에서 잘 되던 정상 출력은 그대로 통과 — 회귀 없음).
/// ② 실패 시 변형 키(structure/parts, sections/chapters, brief/summary 등)를 매핑.
pub(crate) fn parse_outline(text: &str) -> Option<OutlineJson> {
    let js = extract_json(text);
    // ① 엄격 — 정상 스키마면 즉시 채택.
    if let Ok(p) = serde_json::from_str::<OutlineJson>(js) {
        if !p.chapters.is_empty() {
            return Some(p);
        }
    }
    // ② 관대 — Value로 받아 변형 스키마를 흡수.
    let v: serde_json::Value = serde_json::from_str(js).ok()?;
    // 최상위 장 배열: 객체면 후보 키, 배열이면 그대로.
    let top: Vec<serde_json::Value> = if let Some(arr) = v.as_array() {
        arr.clone()
    } else {
        // 객체가 아니면(스칼라) None — v.as_object()?가 그 역할까지 겸한다
        json_arr(v.as_object()?, &["chapters", "structure", "parts", "outline", "toc", "목차"])?.clone()
    };
    let sec_keys = ["sections", "chapters", "subsections", "items", "절"];
    let title_keys = ["title", "name", "heading", "제목"];
    let brief_keys = ["brief", "summary", "description", "content", "desc", "요약"];
    let mut chapters: Vec<OutlineChapter> = Vec::new();
    let mut loose: Vec<OutlineSection> = Vec::new(); // 하위 배열 없는 잎 요소(평면 목록 대비)
    for el in &top {
        let Some(o) = el.as_object() else { continue };
        let title = json_str(o, &title_keys);
        if let Some(subs) = json_arr(o, &sec_keys) {
            let sections: Vec<OutlineSection> = subs
                .iter()
                .filter_map(|s| s.as_object())
                .map(|so| OutlineSection { title: json_str(so, &title_keys), brief: json_str(so, &brief_keys) })
                .filter(|s| !s.title.is_empty())
                .collect();
            if !sections.is_empty() {
                chapters.push(OutlineChapter { title, sections });
            }
        } else if !title.is_empty() {
            // 장 없이 절만 평면 나열된 경우 → 한 장으로 모음.
            loose.push(OutlineSection { title, brief: json_str(o, &brief_keys) });
        }
    }
    if !loose.is_empty() {
        chapters.push(OutlineChapter { title: "본문".into(), sections: loose });
    }
    if chapters.is_empty() {
        None
    } else {
        Some(OutlineJson { chapters })
    }
}

/// 장 C개를 권 P개로 균등 분할할 때 **각 권이 시작하는 장 인덱스**(0-기반, 첫 권 포함).
/// P<=1이거나 장이 없으면 빈 목록(권 없음). 나머지는 앞 권부터 1장씩 더 받는다.
pub(crate) fn part_boundaries(chapter_count: usize, parts: i64) -> Vec<usize> {
    if parts <= 1 || chapter_count == 0 {
        return Vec::new();
    }
    let p = (parts as usize).min(chapter_count);
    (0..p).map(|i| i * chapter_count / p).collect()
}

/// 기획으로 목차 트리를 AI 생성해 **기존 목차를 교체**한다(성공 시에만 교체).
/// 워커(kind='outline' 잡)에서 호출 — 실패는 anyhow 오류로 올려 잡 재시도/failed 처리에 맡긴다.
///
/// 응답을 기다리는 사이 "종료"로 잡이 사라졌으면 아무것도 바꾸지 않는다 (D-309) —
/// 교체는 원고와 버전 이력을 함께 지우므로 늦은 결과를 받아들이면 되돌릴 길이 없다. 잡을 넣은 뒤
/// 저장된 글이 있어도 바꾸지 않는다 (D-316).
pub async fn generate_outline(
    state: &AppState,
    job_id: i64,
    project_id: i64,
    params: &OutlineGenParams,
) -> anyhow::Result<OutlineOutcome> {
    // 이미 바꿀 수 없으면 모델을 부르지 않는다.
    if saved_since(params, &manuscript_stamps(&state.pool, project_id).await?) {
        return Ok(OutlineOutcome::ManuscriptChanged);
    }
    let Some((title, pkind, genre, logline, tone, synopsis, target_chars, writing_lang)) =
        sqlx::query_as::<_, (String, String, String, String, String, String, i64, String)>(
            "SELECT title, kind, genre, logline, tone, synopsis, target_chars, writing_lang
             FROM book_projects WHERE id=$1",
        )
        .bind(project_id)
        .fetch_optional(&state.pool)
        .await?
    else {
        anyhow::bail!("프로젝트 없음");
    };
    let preset = studio_preset(state, "planner").await?;
    let writer = super::owner_metered(
        state,
        project_id,
        crate::ai::writer_from_preset(&preset, &state.http, state.config.ai_timeout()),
    )
    .await; // D-149
    // 절당 글자수(기본 2000) → 절 수·장 수 제약 문구를 동적으로 구성.
    let chars_per = params.chars_per.filter(|n| *n > 0).unwrap_or(2000).clamp(300, 20000);
    let ch_opt = params.chapters.filter(|n| *n > 0).map(|n| n.min(100));
    let sp_opt = params.sections_per.filter(|n| *n > 0).map(|n| n.min(30));
    let constraint = match (ch_opt, sp_opt) {
        (Some(c), Some(s)) => {
            format!("반드시 정확히 {c}개의 '장', 그리고 각 장마다 반드시 정확히 {s}개의 '절'(총 {}개 절)", c * s)
        }
        (Some(c), None) => {
            let total = (target_chars / chars_per).max(c).min(300);
            format!("반드시 정확히 {c}개의 '장'(절은 각 장에 적절히 배분, 총 약 {total}개 절)")
        }
        (None, Some(s)) => {
            let total = (target_chars / chars_per).max(s).min(300);
            let chs = (total / s).max(1);
            format!("각 장마다 반드시 정확히 {s}개의 '절'(약 {chs}개 장)")
        }
        (None, None) => {
            let total = (target_chars / chars_per).clamp(2, 200);
            format!("약 {total}개의 '절'")
        }
    };
    // 개수를 명시한 경우, 스키마 뒤에 '절대 조건'으로 한 번 더 못박아 모델 준수율을 높인다.
    let count_emphasis = match (ch_opt, sp_opt) {
        (Some(c), Some(s)) => format!(
            "\n\n[개수 엄수 — 절대 조건] chapters 배열 길이는 정확히 {c}, 각 chapter의 sections 배열 길이는 정확히 {s}여야 합니다. 어떤 경우에도 이보다 많거나 적게 만들지 말고, 이야기를 이 개수 안에서 완결되게 배분하세요."
        ),
        (Some(c), None) => format!(
            "\n\n[개수 엄수 — 절대 조건] chapters 배열 길이는 정확히 {c}여야 합니다. 어떤 경우에도 이보다 많거나 적게 만들지 말고, 이야기를 {c}개 장 안에서 완결되게 배분하세요."
        ),
        (None, Some(s)) => format!(
            "\n\n[개수 엄수 — 절대 조건] 각 chapter의 sections 배열 길이는 정확히 {s}여야 합니다. 어떤 경우에도 이보다 많거나 적게 만들지 마세요."
        ),
        (None, None) => String::new(),
    };
    let system = "당신은 전문 편집자입니다. 주어진 기획으로 책의 목차(장/절)를 설계합니다. \
                  지정된 장·절 개수는 반드시 정확히 지켜야 하는 절대 조건입니다(더도 덜도 안 됨 — \
                  배열 길이를 지정된 수와 정확히 일치시키세요). 반드시 JSON만 출력하세요(설명·코드펜스 금지)."
        .to_string();
    let system = with_lang(system, &writing_lang); // D-094: 목차도 산출물 언어로
    let kind_label = if pkind == "nonfiction" { "논픽션" } else { "소설" };
    // 작품 바이블의 플롯 비트를 구조 가이드로 주입(§1).
    let beats = super::PromptBible::load(&state.pool, project_id).await?.beats();
    let beats_block = if beats.is_empty() {
        String::new()
    } else {
        let mut s = String::from("\n[플롯 구조(이 단계 흐름을 따르도록 장을 배치)]\n");
        for beat in &beats {
            s.push_str(&format!("- {beat}\n"));
        }
        s
    };
    let prompt = format!(
        "[기획]\n제목: {}\n종류: {}\n장르: {}\n로그라인: {}\n톤: {}\n시놉시스:\n{}\n{}\n\
         {}로 구성된 목차를 아래 JSON 스키마로 작성:\n\
         {{\"chapters\":[{{\"title\":\"장 제목\",\"sections\":[{{\"title\":\"절 제목\",\"brief\":\"이 절에서 다룰 핵심 1~2문장\"}}]}}]}}{}",
        title, kind_label, genre, logline, tone, synopsis, beats_block, constraint, count_emphasis
    );
    // 구조화 출력(JSON 스키마 강제) — 추론형 등 모델이 임의 스키마로 답하는 것을 막는다.
    // 백엔드가 미지원이면 ai 계층이 일반 호출로 폴백(로컬 호환 보존).
    let schema = serde_json::json!({
        "type": "object",
        "properties": {
            "chapters": {"type": "array", "items": {
                "type": "object",
                "properties": {
                    "title": {"type": "string"},
                    "sections": {"type": "array", "items": {
                        "type": "object",
                        "properties": {"title": {"type": "string"}, "brief": {"type": "string"}},
                        "required": ["title", "brief"]
                    }}
                },
                "required": ["title", "sections"]
            }}
        },
        "required": ["chapters"]
    });
    let text = writer.generate_json(&system, &prompt, preset.max_tokens(), schema).await?;
    // 관대한 파싱(엄격 우선 → 변형 스키마 흡수) — 로컬에서 잘 되던 출력은 그대로 통과.
    let Some(parsed) = parse_outline(&text) else {
        anyhow::bail!("응답 JSON 파싱 실패: {}", text.chars().take(200).collect::<String>());
    };
    // 절당 목표 글자수는 사용자가 지정한 chars_per를 그대로 사용.
    let per = chars_per;

    // 기존 목차 교체 — DELETE 부터 INSERT 까지 한 트랜잭션 (D-138).
    // 예전에는 개별 문장이라, 삭제 후 삽입 도중 실패하면 **목차가 빈 채로 남았다**
    // (리비전도 CASCADE 로 함께 사라져 복구 불가). 이제 중간 실패 시 통째로 롤백된다.
    let mut tx = state.pool.begin().await?;
    // 잡 행을 잠근다 — "종료"가 끼어들면 이 교체가 끝난 뒤에 처리된다.
    let ours: Option<i64> =
        sqlx::query_scalar("SELECT id FROM book_jobs WHERE id=$1 AND status='running' FOR UPDATE")
            .bind(job_id)
            .fetch_optional(&mut *tx)
            .await?;
    if ours.is_none() {
        return Ok(OutlineOutcome::Stopped);
    }
    // 저장 중인 글이 커밋되기를 기다렸다가 다시 읽는다. 여기부터 커밋까지는 새로 저장할 수 없다.
    sqlx::query("SELECT id FROM book_nodes WHERE project_id=$1 ORDER BY order_index, id FOR UPDATE")
        .bind(project_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "SELECT node_id FROM book_node_drafts
          WHERE node_id IN (SELECT id FROM book_nodes WHERE project_id=$1) ORDER BY node_id FOR UPDATE",
    )
    .bind(project_id)
    .execute(&mut *tx)
    .await?;
    if saved_since(params, &manuscript_stamps(&mut *tx, project_id).await?) {
        return Ok(OutlineOutcome::ManuscriptChanged);
    }
    sqlx::query("DELETE FROM book_nodes WHERE project_id=$1")
        .bind(project_id)
        .execute(&mut *tx)
        .await?;
    // 권 구분자(D-108): 지정 권 수만큼 장을 균등 분할해 시작 지점에 꽂는다.
    // 제목은 산출물 언어(D-094)로 "{n}권"류 기본값 — 이후 목차에서 자유 수정.
    let boundaries = part_boundaries(parsed.chapters.len(), params.parts.unwrap_or(0));
    let mut part_no = 0usize;
    let mut oi = 0i64;
    for (ci, ch) in parsed.chapters.into_iter().enumerate() {
        if boundaries.contains(&ci) {
            part_no += 1;
            let ptitle = crate::i18n::translate(&writing_lang, "st.part_default_n")
                .replace("{n}", &part_no.to_string());
            sqlx::query(
                "INSERT INTO book_nodes (project_id, parent_id, order_index, depth, kind, title)
                 VALUES ($1, NULL, $2, 0, 'part', $3)",
            )
            .bind(project_id)
            .bind(oi)
            .bind(ptitle)
            .execute(&mut *tx)
            .await?;
            oi += 1;
        }
        let chap_id: i64 = sqlx::query_scalar(
            "INSERT INTO book_nodes (project_id, parent_id, order_index, depth, kind, title)
             VALUES ($1, NULL, $2, 0, 'chapter', $3) RETURNING id",
        )
        .bind(project_id)
        .bind(oi)
        .bind(ch.title.trim())
        .fetch_one(&mut *tx)
        .await?;
        oi += 1;
        for se in ch.sections {
            sqlx::query(
                "INSERT INTO book_nodes (project_id, parent_id, order_index, depth, kind, title, brief, target_chars, status)
                 VALUES ($1,$2,$3,1,'section',$4,$5,$6,'pending')",
            )
            .bind(project_id)
            .bind(chap_id)
            .bind(oi)
            .bind(se.title.trim())
            .bind(se.brief.trim())
            .bind(per)
            .execute(&mut *tx)
            .await?;
            oi += 1;
        }
    }
    // 정해 둔 공개 범위는 지운 절을 센 것이다 — 새 절은 하나도 공개하지 않은 채 시작한다 (D-331).
    sqlx::query("UPDATE book_projects SET published_upto=0 WHERE id=$1 AND published_upto > 0")
        .bind(project_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE book_projects SET status='outlined' WHERE id=$1 AND status='planning'")
        .bind(project_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(OutlineOutcome::Replaced)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_json_strips_code_fence() {
        assert_eq!(extract_json("```json\n{\"a\":1}\n```"), "{\"a\":1}");
        assert_eq!(extract_json("```\n{\"a\":1}\n```"), "{\"a\":1}");
        assert_eq!(extract_json("  {\"a\":1}  "), "{\"a\":1}");
        assert_eq!(extract_json("결과입니다:\n```json\n{\"a\":[1]}\n```\n끝."), "{\"a\":[1]}");
        assert_eq!(extract_json("목록: [{\"a\":1}] 입니다"), "[{\"a\":1}]");
        assert_eq!(extract_json("글만 있음"), "글만 있음");
    }

    #[test]
    fn part_boundaries_split_chapters_evenly() {
        // 장 10개를 3권으로: 앞 권부터 4·3·3 — 시작 인덱스 0,4,7... (i*C/P: 0,3,6)
        assert_eq!(part_boundaries(10, 3), vec![0, 3, 6]);
        // 정확히 나누어떨어지면 균등.
        assert_eq!(part_boundaries(6, 2), vec![0, 3]);
        // 권 수 ≥ 장 수면 장마다 한 권씩(중복 시작 없음).
        assert_eq!(part_boundaries(2, 5), vec![0, 1]);
        // 1권 이하·빈 목차는 구분자 없음.
        assert!(part_boundaries(10, 1).is_empty());
        assert!(part_boundaries(0, 3).is_empty());
    }

    #[test]
    fn parse_outline_json_shape() {
        let j = r#"{"chapters":[{"title":"1장","sections":[{"title":"1절","brief":"핵심"},{"title":"2절"}]}]}"#;
        let p: OutlineJson = serde_json::from_str(j).unwrap();
        assert_eq!(p.chapters.len(), 1);
        assert_eq!(p.chapters[0].sections.len(), 2);
        assert_eq!(p.chapters[0].sections[0].brief, "핵심");
        assert_eq!(p.chapters[0].sections[1].brief, ""); // brief 누락도 허용
    }

    #[test]
    fn parse_outline_tolerant() {
        // ① 정상 스키마(로컬에서 잘 되던 출력) — 그대로 통과(회귀 없음). 코드펜스도 허용.
        let ok = "```json\n{\"chapters\":[{\"title\":\"1장\",\"sections\":[{\"title\":\"1절\",\"brief\":\"핵심\"}]}]}\n```";
        let p = parse_outline(ok).expect("정상 스키마");
        assert_eq!(p.chapters.len(), 1);
        assert_eq!(p.chapters[0].sections[0].brief, "핵심");

        // ② 추론형 모델 변형 스키마(structure/part/chapter_number/summary) — 흡수해야.
        let weird = r#"{"title":"테스트","structure":[
            {"part":1,"title":"1부","chapters":[
                {"chapter_number":1,"title":"파도","summary":"도착"},
                {"chapter_number":2,"title":"숲","summary":"탐험"}
            ]},
            {"part":2,"title":"2부","chapters":[
                {"chapter_number":3,"title":"유적","summary":"발견"}
            ]}
        ]}"#;
        let p = parse_outline(weird).expect("변형 스키마 복구");
        assert_eq!(p.chapters.len(), 2, "part→chapter 매핑");
        assert_eq!(p.chapters[0].title, "1부");
        assert_eq!(p.chapters[0].sections.len(), 2, "chapters→sections 매핑");
        assert_eq!(p.chapters[0].sections[0].title, "파도");
        assert_eq!(p.chapters[0].sections[0].brief, "도착", "summary→brief 매핑");

        // ③ 도저히 못 읽으면 None.
        assert!(parse_outline("그냥 산문 텍스트, JSON 아님").is_none());
    }

    #[test]
    fn gen_params_roundtrip_via_directive() {
        // 핸들러가 directive에 JSON으로 넣고 워커가 복원 — 필드 누락/빈 JSON도 안전해야 한다.
        let p = OutlineGenParams { parts: Some(2), chapters: Some(10), sections_per: None, chars_per: Some(1500), manuscript: None };
        let s = serde_json::to_string(&p).unwrap();
        let back: OutlineGenParams = serde_json::from_str(&s).unwrap();
        assert_eq!((back.parts, back.chapters, back.sections_per, back.chars_per), (Some(2), Some(10), None, Some(1500)));
        let empty: OutlineGenParams = serde_json::from_str("{}").unwrap();
        assert_eq!((empty.parts, empty.chapters, empty.sections_per, empty.chars_per), (None, None, None, None));
    }
}
