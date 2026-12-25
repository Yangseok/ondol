//! 프롬프트에 넣는 작품 설정 자료 (D-318) — **모델에 보낼 설정은 여기서만 읽는다.**
//!
//! 필드가 비공개라 다른 곳에서 만들 수 없다. "AI에 보내지 않기"(D-324)는 이 파일의 조회에만 걸려 있고,
//! 집필·퇴고·후처리·비평·리포트·제안·목차·선택 문장·이어쓰기가 함께 따른다.
//! 작가가 보는 화면(바이블·복선·발행 전 확인)은 이 타입을 쓰지 않는다 — 숨긴 항목도 보여야 한다.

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
    /// (라벨, 아직 회수 안 됨)
    threads: Vec<(String, bool)>,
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
                "SELECT label, status='open' FROM book_threads
                  WHERE project_id=$1 AND NOT ai_hidden ORDER BY id",
            )
            .bind(project_id)
            .fetch_all(pool)
            .await?,
            hidden: sqlx::query_as(
                r#"SELECT 'canon', statement FROM book_canon WHERE project_id=$1 AND ai_hidden
                   UNION ALL SELECT 'character', name FROM book_characters WHERE project_id=$1 AND ai_hidden
                   UNION ALL SELECT 'lore', "key" FROM book_lore WHERE project_id=$1 AND ai_hidden
                   UNION ALL SELECT 'beat', label FROM book_plot_beats WHERE project_id=$1 AND ai_hidden
                   UNION ALL SELECT 'thread', label FROM book_threads WHERE project_id=$1 AND ai_hidden"#,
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
        self.threads.iter().filter(|(_, open)| *open).map(|(label, _)| label.clone()).collect()
    }

    /// 바이블 제안이 겹치지 않게 알려 줄 기존 항목. 모르는 종류면 `None`.
    pub fn existing(&self, target: &str) -> Option<Vec<String>> {
        Some(match target {
            "canon" => self.canon.clone(),
            "character" => self.characters.iter().map(|c| c.name.clone()).collect(),
            "lore" => self.lore.iter().map(|(key, _)| key.clone()).collect(),
            "beat" => self.beats.iter().map(|(label, _)| label.clone()).collect(),
            "thread" => self.threads.iter().map(|(label, _)| label.clone()).collect(),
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
