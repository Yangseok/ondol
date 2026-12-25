//! 프롬프트에 넣는 작품 설정 자료 (D-318) — **모델에 보낼 설정은 여기서만 읽는다.**
//!
//! 필드가 비공개라 다른 곳에서 만들 수 없다. "AI에 보내지 않기"(D-324)는 이 파일의 조회에만 걸려 있고,
//! 집필·퇴고·후처리·비평·리포트·제안·목차·선택 문장·이어쓰기가 함께 따른다.
//! 작가가 보는 화면(바이블·복선·발행 전 확인)은 이 타입을 쓰지 않는다 — 숨긴 항목도 보여야 한다.
//!
//! 관계·사건·복선의 거둘 회차는 **어느 회차를 쓰는가**에 따라 달라진다 (D-326). 그래서 회차를 받는 함수
//! (`relations_at`·`events_at`·`open_threads_at`)로만 내준다 — 뒤 회차의 것이 앞 회차 프롬프트에 들어갈 길이 없다.

use crate::domain::storyline::{effective_relations, event_visible, Start};

/// 숨길 수 있는 인물 칸. 이름은 없다 — 이름을 숨기려면 인물 전체를 숨긴다.
pub const CHARACTER_FIELDS: [&str; 5] = ["role", "personality", "voice", "motivation", "secret"];

/// 한 책의 설정 자료. 승인됐고 작가가 숨기지 않은 것만 담는다 (D-158, D-324).
#[derive(Debug, Default)]
pub struct PromptBible {
    canon: Vec<String>,
    characters: Vec<Character>,
    /// (이름표, 설명)
    lore: Vec<(String, String)>,
    /// (단계명, 설명)
    beats: Vec<(String, String)>,
    /// (라벨, 아직 회수 안 됨, 거두기로 한 회차)
    threads: Vec<(String, bool, Option<i64>)>,
    relations: Vec<Relation>,
    events: Vec<Event>,
    /// 숨긴 항목의 이름 (종류, 이름). 밖으로 내주지 않는다 — 겹치는 것을 서버에서 걸러 낼 때만 쓴다.
    hidden: Vec<(String, String)>,
}

#[derive(Debug, sqlx::FromRow)]
struct Character {
    name: String,
    role: String,
    personality: String,
    voice: String,
    motivation: String,
    secret: String,
}

/// 관계 한 줄. 두 인물 가운데 하나라도 숨겼으면 조회에서 빠진다 — 숨긴 이름이 관계 줄로 새지 않는다.
#[derive(Debug, sqlx::FromRow)]
struct Relation {
    from_id: i64,
    to_id: i64,
    from_name: String,
    to_name: String,
    label: String,
    note: String,
    from_start: bool,
    /// 시작 회차의 목차 순서. 회차를 옮기면 따라 바뀐다.
    start_order: Option<i64>,
}

#[derive(Debug, sqlx::FromRow)]
struct Event {
    title: String,
    note: String,
    story_time: String,
    /// 이 사건이 나오는 회차의 목차 순서. 회차가 지워졌으면 비어 있고 어디에도 넣지 않는다.
    node_order: Option<i64>,
}

impl PromptBible {
    pub async fn load(pool: &sqlx::PgPool, project_id: i64) -> Result<Self, sqlx::Error> {
        // 숨긴 칸은 조회에서 비운다 — 숨긴 글자가 이 프로세스의 프롬프트 조립 쪽으로 아예 넘어오지 않는다.
        let field = |name: &str| format!("CASE WHEN '{name}' = ANY(ai_hidden_fields) THEN '' ELSE {name} END AS {name}");
        let fields: Vec<String> = CHARACTER_FIELDS.iter().map(|f| field(f)).collect();
        Ok(Self {
            canon: sqlx::query_scalar(
                "SELECT statement FROM book_canon
                  WHERE project_id=$1 AND status='approved' AND NOT ai_hidden ORDER BY id",
            )
            .bind(project_id)
            .fetch_all(pool)
            .await?,
            characters: sqlx::query_as(&format!(
                "SELECT name, {} FROM book_characters
                  WHERE project_id=$1 AND NOT ai_hidden ORDER BY order_index, id",
                fields.join(", ")
            ))
            .bind(project_id)
            .fetch_all(pool)
            .await?,
            lore: sqlx::query_as(
                r#"SELECT "key", value FROM book_lore
                    WHERE project_id=$1 AND NOT ai_hidden ORDER BY order_index, id"#,
            )
            .bind(project_id)
            .fetch_all(pool)
            .await?,
            beats: sqlx::query_as(
                "SELECT label, description FROM book_plot_beats
                  WHERE project_id=$1 AND NOT ai_hidden ORDER BY order_index, id",
            )
            .bind(project_id)
            .fetch_all(pool)
            .await?,
            threads: sqlx::query_as(
                "SELECT label, status='open', due_node FROM book_threads
                  WHERE project_id=$1 AND NOT ai_hidden ORDER BY id",
            )
            .bind(project_id)
            .fetch_all(pool)
            .await?,
            // 시작 회차는 이 책의 절일 때만 자리로 친다 — 남의 책 번호가 섞여 있어도 순서를 빌려 오지 않는다.
            relations: sqlx::query_as(
                "SELECT r.from_character AS from_id, r.to_character AS to_id, a.name AS from_name, b.name AS to_name,
                        r.label, r.note, r.from_start, n.order_index AS start_order
                   FROM book_relations r
                   JOIN book_characters a ON a.id = r.from_character AND a.project_id = r.project_id AND NOT a.ai_hidden
                   JOIN book_characters b ON b.id = r.to_character AND b.project_id = r.project_id AND NOT b.ai_hidden
                   LEFT JOIN book_nodes n ON n.id = r.from_node AND n.project_id = r.project_id AND n.kind = 'section'
                  WHERE r.project_id=$1 AND NOT r.ai_hidden ORDER BY r.id",
            )
            .bind(project_id)
            .fetch_all(pool)
            .await?,
            events: sqlx::query_as(
                "SELECT e.title, e.note, e.story_time, n.order_index AS node_order
                   FROM book_events e
                   LEFT JOIN book_nodes n ON n.id = e.node_id AND n.project_id = e.project_id AND n.kind = 'section'
                  WHERE e.project_id=$1 AND NOT e.ai_hidden ORDER BY e.story_order, e.id",
            )
            .bind(project_id)
            .fetch_all(pool)
            .await?,
            hidden: sqlx::query_as(
                r#"SELECT 'canon', statement FROM book_canon WHERE project_id=$1 AND ai_hidden
                   UNION ALL SELECT 'character', name FROM book_characters WHERE project_id=$1 AND ai_hidden
                   UNION ALL SELECT 'lore', "key" FROM book_lore WHERE project_id=$1 AND ai_hidden
                   UNION ALL SELECT 'beat', label FROM book_plot_beats WHERE project_id=$1 AND ai_hidden
                   UNION ALL SELECT 'thread', label FROM book_threads WHERE project_id=$1 AND ai_hidden
                   UNION ALL SELECT 'relation', a.name || ' → ' || b.name
                     FROM book_relations r JOIN book_characters a ON a.id = r.from_character
                     JOIN book_characters b ON b.id = r.to_character WHERE r.project_id=$1 AND r.ai_hidden
                   UNION ALL SELECT 'event', title FROM book_events WHERE project_id=$1 AND ai_hidden"#,
            )
            .bind(project_id)
            .fetch_all(pool)
            .await?,
        })
    }

    pub fn canon(&self) -> &[String] {
        &self.canon
    }

    /// 집필·퇴고용 인물 한 줄 — "이름(역할) — 성격 …; 말투 …; 동기 …". 빈 칸은 뺀다.
    pub fn characters(&self) -> Vec<String> {
        self.characters
            .iter()
            .map(|c| {
                let mut s = c.name.trim().to_string();
                if !c.role.trim().is_empty() {
                    s.push_str(&format!("({})", c.role.trim()));
                }
                let parts: Vec<String> = [("성격", &c.personality), ("말투", &c.voice), ("동기", &c.motivation), ("비밀", &c.secret)]
                    .into_iter()
                    .filter(|(_, v)| !v.trim().is_empty())
                    .map(|(label, v)| format!("{label} {}", v.trim()))
                    .collect();
                if !parts.is_empty() {
                    s.push_str(" — ");
                    s.push_str(&parts.join("; "));
                }
                s
            })
            .collect()
    }

    /// 비평·리포트용 인물 한 줄.
    pub fn character_notes(&self) -> Vec<String> {
        self.characters
            .iter()
            .map(|c| {
                let mut s = format!("{}({}) 성격:{} 말투:{}", c.name, c.role, c.personality, c.voice);
                if !c.secret.trim().is_empty() {
                    s.push_str(&format!(" 비밀:{}", c.secret.trim()));
                }
                s
            })
            .collect()
    }

    pub fn lore(&self) -> Vec<String> {
        labeled(&self.lore)
    }

    pub fn beats(&self) -> Vec<String> {
        labeled(&self.beats)
    }

    /// 아직 회수 안 된 복선.
    pub fn open_threads(&self) -> Vec<String> {
        self.threads.iter().filter(|(_, open, _)| *open).map(|(label, _, _)| label.clone()).collect()
    }

    /// `node_id` 절을 쓸 때의 열린 복선 — 이 절에서 거두기로 한 것에만 "이번 절에서 회수"를 붙인다 (D-326).
    /// 다른 절에서 거두기로 한 것은 표시 없이 그대로 간다(언제 거둘지는 그 절을 쓸 때 알린다).
    pub fn open_threads_at(&self, node_id: i64) -> Vec<String> {
        self.threads
            .iter()
            .filter(|(_, open, _)| *open)
            .map(|(label, _, due)| if *due == Some(node_id) { format!("{} ({DUE_NOW})", label.trim()) } else { label.clone() })
            .collect()
    }

    /// 목차 순서 `order` 의 절을 쓸 때의 인물 관계 — 두 사람마다 그 절까지 시작된 것 가운데 가장 나중 것 하나 (D-326).
    /// "누가 → 누구를: 관계 — 덧붙임". 뒤 회차에서 시작하는 관계와 시작 회차가 지워진 관계는 없다.
    pub fn relations_at(&self, order: i64) -> Vec<String> {
        let rows: Vec<(i64, i64, Start)> =
            self.relations.iter().map(|r| (r.from_id, r.to_id, Start::from_row(r.from_start, r.start_order))).collect();
        effective_relations(&rows, order)
            .into_iter()
            .map(|i| {
                let r = &self.relations[i];
                let mut s = format!("{} → {}: {}", r.from_name.trim(), r.to_name.trim(), r.label.trim());
                if !r.note.trim().is_empty() {
                    s.push_str(&format!(" — {}", r.note.trim()));
                }
                s
            })
            .collect()
    }

    /// 목차 순서 `order` 의 절까지 나온 사건 — 이야기 속에서 일어난 차례대로 (D-326).
    /// "언제: 무슨 일 — 덧붙임". 뒤 회차에 나오는 사건과 나오는 회차가 지워진 사건은 없다.
    pub fn events_at(&self, order: i64) -> Vec<String> {
        self.events
            .iter()
            .filter(|e| event_visible(e.node_order, order))
            .map(|e| {
                let mut s = if e.story_time.trim().is_empty() { e.title.trim().to_string() } else { format!("{}: {}", e.story_time.trim(), e.title.trim()) };
                if !e.note.trim().is_empty() {
                    s.push_str(&format!(" — {}", e.note.trim()));
                }
                s
            })
            .collect()
    }

    /// 바이블 제안이 겹치지 않게 알려 줄 기존 항목. 모르는 종류면 `None`.
    pub fn existing(&self, target: &str) -> Option<Vec<String>> {
        Some(match target {
            "canon" => self.canon.clone(),
            "character" => self.characters.iter().map(|c| c.name.clone()).collect(),
            "lore" => self.lore.iter().map(|(key, _)| key.clone()).collect(),
            "beat" => self.beats.iter().map(|(label, _)| label.clone()).collect(),
            "thread" => self.threads.iter().map(|(label, _, _)| label.clone()).collect(),
            _ => return None,
        })
    }

    /// 이미 있는 캐논인가 — 숨긴 것까지 본다. 모델이 원고에서 같은 사실을 다시 뽑아도 두 번 쌓지 않는다.
    pub fn has_canon(&self, statement: &str) -> bool {
        let wanted = fold(statement);
        self.canon.iter().any(|c| fold(c) == wanted) || self.is_hidden("canon", statement)
    }

    /// 모델이 낸 제안에서 숨긴 항목과 이름이 같은 것을 뺀다 (D-324).
    ///
    /// 숨긴 이름은 "이미 있는 항목"으로 모델에 알려 주지 않으므로 모델이 같은 이름을 다시 낼 수 있다.
    /// 그대로 보여 주면 작가가 숨긴 것과 같은 항목이 하나 더 생기고, 그것은 숨겨지지 않은 채 프롬프트에 들어간다.
    pub fn without_hidden(&self, target: &str, items: Vec<serde_json::Value>) -> Vec<serde_json::Value> {
        let key = match target {
            "character" => "name",
            "lore" => "key",
            "beat" | "thread" => "label",
            "relation" | "event" => "title",
            _ => "statement",
        };
        items
            .into_iter()
            .filter(|item| {
                let name = item.as_str().or_else(|| item.get(key).and_then(|v| v.as_str()));
                !name.is_some_and(|name| self.is_hidden(target, name))
            })
            .collect()
    }

    /// 작가가 숨긴 이름인가 — 관계 제안의 두 사람을 볼 때 쓴다 (D-326).
    pub fn hides(&self, target: &str, name: &str) -> bool {
        self.is_hidden(target, name)
    }

    fn is_hidden(&self, target: &str, name: &str) -> bool {
        let wanted = fold(name);
        self.hidden.iter().any(|(kind, hidden)| kind == target && fold(hidden) == wanted)
    }

    #[cfg(test)]
    pub(super) fn sample(canon: &[&str], lore: &[(&str, &str)]) -> Self {
        Self {
            canon: canon.iter().map(|s| s.to_string()).collect(),
            lore: lore.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            ..Self::default()
        }
    }
}

/// 이 절에서 거두기로 한 복선에 붙이는 말.
const DUE_NOW: &str = "이번 절에서 회수";

/// 글자 상한까지만 담는다(0=무제한) — (담은 줄, 넘쳐서 뺀 수). 앞에서부터 담고, 넘치는 줄부터는 모두 뺀다.
pub fn capped_lines(items: Vec<String>, cap: usize) -> (Vec<String>, usize) {
    if cap == 0 {
        return (items, 0);
    }
    let mut used = 0;
    let keep = items
        .iter()
        .take_while(|line| {
            used += line.chars().count();
            used <= cap
        })
        .count();
    let dropped = items.len() - keep;
    (items.into_iter().take(keep).collect(), dropped)
}

/// 이름을 견줄 때의 모양 — 앞뒤·사이 공백과 대소문자 차이는 같은 이름으로 본다.
fn fold(s: &str) -> String {
    // 보이지 않는 글자·풀어 쓴 자모·전각 글자는 설정 제안의 "같은 내용"과 같은 함수로 맞춘다 (D-325).
    crate::domain::quote::plain(s).split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// "이름표: 설명" — 설명이 없으면 이름표만.
fn labeled(items: &[(String, String)]) -> Vec<String> {
    items
        .iter()
        .map(|(k, v)| if v.trim().is_empty() { k.trim().to_string() } else { format!("{}: {}", k.trim(), v.trim()) })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn bible() -> PromptBible {
        PromptBible {
            canon: vec!["등대는 북쪽에 있다.".into()],
            hidden: vec![
                ("canon".into(), "역장은 살아 있다".into()),
                ("character".into(), "윤 역장".into()),
                ("thread".into(), "Red Key".into()),
            ],
            ..PromptBible::default()
        }
    }

    #[test]
    fn suggestions_matching_a_hidden_name_are_dropped() {
        let b = bible();
        // 공백과 대소문자만 다른 이름은 같은 이름이다.
        let kept = b.without_hidden("character", vec![json!({"name": "  윤   역장 "}), json!({"name": "윤 역장님"}), json!({"name": "서린"})]);
        assert_eq!(kept, vec![json!({"name": "윤 역장님"}), json!({"name": "서린"})]);
        let kept = b.without_hidden("thread", vec![json!({"label": "red  key"}), json!({"label": "blue key"})]);
        assert_eq!(kept, vec![json!({"label": "blue key"})]);
        // 캐논 제안은 글자열로 온다. 객체로 와도 같은 규칙이다.
        let kept = b.without_hidden("canon", vec![json!("역장은 살아 있다"), json!({"statement": "역장은  살아 있다"}), json!("새 사실")]);
        assert_eq!(kept, vec![json!("새 사실")]);
    }

    /// 숨긴 이름을 보이지 않는 글자나 풀어 쓴 자모로 바꿔 내도 같은 이름이다 (D-325 검수 1).
    #[test]
    fn a_hidden_name_is_matched_through_invisible_and_decomposed_letters() {
        let b = bible();
        let kept = b.without_hidden("character", vec![
            json!({"name": "윤\u{200b} 역장"}),
            json!({"name": "\u{feff}윤 역장\u{202c}"}),
            json!({"name": "\u{110b}\u{1172}\u{11ab} \u{110b}\u{1167}\u{11a8}\u{110c}\u{1161}\u{11bc}"}),
            json!({"name": "윤　역장"}),
            json!({"name": "윤 역장님"}),
        ]);
        assert_eq!(kept, vec![json!({"name": "윤 역장님"})]);
        assert_eq!(b.without_hidden("thread", vec![json!({"label": "ｒｅｄ ｋｅｙ"})]), Vec::<serde_json::Value>::new());
        assert!(b.has_canon("역장은\u{200b} 살아 있다"));
    }

    #[test]
    fn only_the_same_kind_collides_and_odd_shapes_pass_through() {
        let b = bible();
        // 숨긴 인물과 같은 이름의 복선은 다른 것이다.
        assert_eq!(b.without_hidden("thread", vec![json!({"label": "윤 역장"})]).len(), 1);
        // 이름 칸이 없거나 글자가 아닌 항목은 판단하지 않고 둔다 — 화면이 버린다.
        let odd = vec![json!({"role": "객"}), json!(3), json!(null), json!({"name": 7})];
        assert_eq!(b.without_hidden("character", odd.clone()), odd);
        assert!(b.without_hidden("lore", vec![]).is_empty());
        assert_eq!(PromptBible::default().without_hidden("character", vec![json!({"name": "윤 역장"})]).len(), 1);
    }

    #[test]
    fn a_fact_is_known_whether_shown_or_hidden() {
        let b = bible();
        assert!(b.has_canon(" 등대는  북쪽에 있다. "));
        assert!(b.has_canon("역장은 살아 있다"));
        assert!(!b.has_canon("등대는 남쪽에 있다."));
        assert!(!b.has_canon(""));
    }

    fn relation(from: (i64, &str), to: (i64, &str), label: &str, note: &str, from_start: bool, start_order: Option<i64>) -> Relation {
        Relation { from_id: from.0, to_id: to.0, from_name: from.1.into(), to_name: to.1.into(), label: label.into(), note: note.into(), from_start, start_order }
    }

    #[test]
    fn relations_follow_the_episode_being_written() {
        let (ido, hajin) = ((1, "서이도"), (2, "문하진"));
        let b = PromptBible {
            relations: vec![
                relation(ido, hajin, "장부의 이름", "얼굴은 모른다", true, None),
                relation(ido, hajin, " 우산을 맡아 준 승객 ", "", false, Some(12)),
                relation(ido, hajin, "지키지 못한 아이", "", false, Some(16)),
                relation(hajin, ido, "역 문을 닫은 아저씨", "", false, Some(12)),
                relation(ido, (3, "윤 역장"), "자리 잃은 관계", "", false, None),
            ],
            ..PromptBible::default()
        };
        assert_eq!(b.relations_at(11), ["서이도 → 문하진: 장부의 이름 — 얼굴은 모른다"]);
        assert_eq!(b.relations_at(12), ["서이도 → 문하진: 우산을 맡아 준 승객", "문하진 → 서이도: 역 문을 닫은 아저씨"]);
        assert_eq!(b.relations_at(16), ["서이도 → 문하진: 지키지 못한 아이", "문하진 → 서이도: 역 문을 닫은 아저씨"]);
        assert!(PromptBible::default().relations_at(3).is_empty());
    }

    #[test]
    fn events_and_due_threads_follow_the_episode_being_written() {
        let event = |title: &str, time: &str, note: &str, node_order| Event { title: title.into(), note: note.into(), story_time: time.into(), node_order };
        let b = PromptBible {
            events: vec![event("막차", "육 년 전 겨울", "아무도 못 봤다", Some(16)), event("폐역", "", "", Some(1)), event("자리 잃은 사건", "", "", None)],
            threads: vec![("오르골".into(), true, Some(7)), ("학생증".into(), true, Some(9)), ("꼬리표".into(), true, None), ("거둔 것".into(), false, Some(7))],
            ..PromptBible::default()
        };
        assert_eq!(b.events_at(0), Vec::<String>::new());
        assert_eq!(b.events_at(1), ["폐역"]);
        assert_eq!(b.events_at(16), ["육 년 전 겨울: 막차 — 아무도 못 봤다", "폐역"]);
        // 거두기로 한 절을 쓸 때만 알린다. 이미 거둔 것은 그 절이어도 없다.
        assert_eq!(b.open_threads_at(7), ["오르골 (이번 절에서 회수)", "학생증", "꼬리표"]);
        assert_eq!(b.open_threads_at(8), ["오르골", "학생증", "꼬리표"]);
        assert_eq!(b.open_threads(), ["오르골", "학생증", "꼬리표"]);
    }

    #[test]
    fn lines_over_the_cap_are_dropped_from_the_end_and_counted() {
        let lines = || vec!["가나다".to_string(), "라마".to_string(), "바".to_string()];
        assert_eq!(capped_lines(lines(), 0), (lines(), 0));
        assert_eq!(capped_lines(lines(), 6), (lines(), 0));
        assert_eq!(capped_lines(lines(), 5), (vec!["가나다".to_string(), "라마".to_string()], 1));
        assert_eq!(capped_lines(lines(), 2), (vec![], 3));
        assert_eq!(capped_lines(vec![], 2), (vec![], 0));
    }

    /// 관계·사건의 글자 상한(D-326, 뜻한 동작): 이야기 속 차례의 **뒤쪽(가장 최근 일)**부터 빠지고,
    /// 첫 줄이 상한보다 길면 하나도 가지 않는다. 줄을 잘라 보내지는 않는다 — 잘린 설정은 틀린 설정이 된다.
    #[test]
    fn the_story_cap_drops_the_latest_lines_first_and_never_cuts_a_line() {
        let events = || vec!["육 년 전: 폐역".to_string(), "그날 밤: 막차".to_string(), "새벽: 첫차".to_string()];
        let (kept, dropped) = capped_lines(events(), 18);
        assert_eq!((kept, dropped), (vec!["육 년 전: 폐역".to_string(), "그날 밤: 막차".to_string()], 1));
        // 넘친 줄 뒤의 짧은 줄도 가지 않는다 — 차례 가운데가 빈 목록을 보내지 않는다.
        let (kept, dropped) = capped_lines(vec!["가".repeat(5), "나".repeat(50), "다".to_string()], 10);
        assert_eq!((kept, dropped), (vec!["가".repeat(5)], 2));
        // 서버가 받는 가장 긴 관계 한 줄(말 200자 + 덧붙임 500자)은 작은 모델의 상한 600자를 넘는다 — 그러면 전부 빠진다.
        let longest = format!("서이도 → 문하진: {} — {}", "가".repeat(200), "나".repeat(500));
        assert_eq!(capped_lines(vec![longest, "짧은 줄".to_string()], crate::book::budget_for(8_000).story_cap), (vec![], 2));
    }

    #[test]
    fn hidden_names_are_not_offered_as_existing_items() {
        let b = bible();
        assert_eq!(b.existing("character"), Some(vec![]));
        assert_eq!(b.existing("canon"), Some(vec!["등대는 북쪽에 있다.".to_string()]));
        assert_eq!(b.existing("bogus"), None);
    }

    #[test]
    fn a_shown_secret_is_part_of_the_character_line() {
        let character = |secret: &str| Character {
            name: "서린".into(), role: "주인공".into(), personality: String::new(), voice: "짧은 말투".into(),
            motivation: String::new(), secret: secret.into(),
        };
        let with = PromptBible { characters: vec![character("왼손잡이다")], ..PromptBible::default() };
        assert_eq!(with.characters(), vec!["서린(주인공) — 말투 짧은 말투; 비밀 왼손잡이다"]);
        assert_eq!(with.character_notes(), vec!["서린(주인공) 성격: 말투:짧은 말투 비밀:왼손잡이다"]);
        // 숨긴 비밀은 조회에서 빈 글로 온다 — 줄의 모양이 칸이 없던 때와 같다.
        let without = PromptBible { characters: vec![character("")], ..PromptBible::default() };
        assert_eq!(without.characters(), vec!["서린(주인공) — 말투 짧은 말투"]);
        assert_eq!(without.character_notes(), vec!["서린(주인공) 성격: 말투:짧은 말투"]);
    }
}
