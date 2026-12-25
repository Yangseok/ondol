//! 프롬프트에 넣는 작품 설정 자료 (D-318) — **모델에 보낼 설정은 여기서만 읽는다.**
//!
//! 필드가 비공개라 다른 곳에서 만들 수 없다. "이 항목은 AI 에게 보이지 않는다" 같은 조건은 이 파일의
//! 조회에만 넣으면 집필·퇴고·후처리·비평·리포트·제안·목차·선택 문장이 함께 따른다.
//! 작가가 보는 화면(바이블·복선·발행 전 확인)은 이 타입을 쓰지 않는다 — 숨긴 항목도 보여야 한다.

/// 한 책의 설정 자료. 승인된 캐논만 담는다 (D-158).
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
}

#[derive(Debug, sqlx::FromRow)]
struct Character {
    name: String,
    role: String,
    personality: String,
    voice: String,
    motivation: String,
}

impl PromptBible {
    pub async fn load(pool: &sqlx::PgPool, project_id: i64) -> Result<Self, sqlx::Error> {
        Ok(Self {
            canon: sqlx::query_scalar(
                "SELECT statement FROM book_canon WHERE project_id=$1 AND status='approved' ORDER BY id",
            )
            .bind(project_id)
            .fetch_all(pool)
            .await?,
            characters: sqlx::query_as(
                "SELECT name, role, personality, voice, motivation FROM book_characters
                  WHERE project_id=$1 ORDER BY order_index, id",
            )
            .bind(project_id)
            .fetch_all(pool)
            .await?,
            lore: sqlx::query_as(
                r#"SELECT "key", value FROM book_lore WHERE project_id=$1 ORDER BY order_index, id"#,
            )
            .bind(project_id)
            .fetch_all(pool)
            .await?,
            beats: sqlx::query_as(
                "SELECT label, description FROM book_plot_beats WHERE project_id=$1 ORDER BY order_index, id",
            )
            .bind(project_id)
            .fetch_all(pool)
            .await?,
            threads: sqlx::query_as(
                "SELECT label, status='open' FROM book_threads WHERE project_id=$1 ORDER BY id",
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
                let parts: Vec<String> = [("성격", &c.personality), ("말투", &c.voice), ("동기", &c.motivation)]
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
            .map(|c| format!("{}({}) 성격:{} 말투:{}", c.name, c.role, c.personality, c.voice))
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

    #[cfg(test)]
    pub(super) fn sample(canon: &[&str], lore: &[(&str, &str)]) -> Self {
        Self {
            canon: canon.iter().map(|s| s.to_string()).collect(),
            lore: lore.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            ..Self::default()
        }
    }
}

/// "이름표: 설명" — 설명이 없으면 이름표만.
fn labeled(items: &[(String, String)]) -> Vec<String> {
    items
        .iter()
        .map(|(k, v)| if v.trim().is_empty() { k.trim().to_string() } else { format!("{}: {}", k.trim(), v.trim()) })
        .collect()
}
