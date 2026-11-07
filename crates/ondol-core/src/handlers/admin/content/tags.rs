//! 태그 번역 (D-290) — `/admin/tags`. 태그 값은 그대로 두고 언어별 표시 이름만 둔다.
//!
//! 태그는 글쓴이가 자유롭게 만드는 문자열이라 게시판처럼 행이 따로 없다. 그래서 화면은
//! **지금 쓰이는 태그**를 모아 보여 주고, 언어마다 이름 칸을 하나씩 준다. 비운 칸은 원래 태그가 보인다.

use std::collections::HashMap;

use axum::extract::{Query, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use serde::Deserialize;
use tower_sessions::Session;

use crate::error::Result;
use crate::handlers::guard::{caps, RequireCap};
use crate::handlers::localize::{all_tags_with_labels, save_tag_label};
use crate::handlers::{page_context, render};
use crate::AppState;

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct TagsQuery {
    pub q: String,
    pub saved: Option<String>,
}

/// GET /admin/tags
pub async fn tags_page(
    State(state): State<AppState>,
    session: Session,
    RequireCap { user, .. }: RequireCap<caps::Boards>,
    Query(q): Query<TagsQuery>,
) -> Result<Response> {
    let langs: Vec<String> = crate::i18n::available()
        .into_iter()
        .filter(|l| *l != state.config.default_lang)
        .collect();
    // 템플릿이 언어 순서대로 칸을 그리도록 (언어, 이름) 목록으로 펼친다.
    #[derive(serde::Serialize)]
    struct Cell {
        lang: String,
        label: String,
    }
    #[derive(serde::Serialize)]
    struct Row {
        tag: String,
        count: i64,
        cells: Vec<Cell>,
    }
    let rows: Vec<Row> = all_tags_with_labels(&state.pool, q.q.trim())
        .await?
        .into_iter()
        .map(|r| Row {
            cells: langs
                .iter()
                .map(|l| Cell { lang: l.clone(), label: r.labels.get(l).cloned().unwrap_or_default() })
                .collect(),
            tag: r.tag,
            count: r.count,
        })
        .collect();
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("tag_rows", &rows);
    ctx.insert("tr_langs", &langs);
    ctx.insert("q", &q.q);
    ctx.insert("saved", &q.saved.is_some());
    Ok(render(&state, "admin/tags.html", &ctx)?.into_response())
}

/// POST /admin/tags — 한 태그의 언어별 이름 저장. 필드 이름은 `label_{lang}`.
pub async fn tags_save(
    State(state): State<AppState>,
    _session: Session,
    RequireCap { .. }: RequireCap<caps::Boards>,
    Form(form): Form<HashMap<String, String>>,
) -> Result<Response> {
    let tag = form.get("tag").map(|t| t.trim().to_string()).unwrap_or_default();
    let back = form.get("q").map(|q| q.trim().to_string()).unwrap_or_default();
    if !tag.is_empty() {
        for lang in crate::i18n::available().into_iter().filter(|l| *l != state.config.default_lang) {
            if let Some(label) = form.get(&format!("label_{lang}")) {
                let label: String = label.trim().chars().take(100).collect();
                save_tag_label(&state.pool, &tag, &lang, &label).await?;
            }
        }
    }
    let q = percent_encoding::utf8_percent_encode(&back, percent_encoding::NON_ALPHANUMERIC);
    Ok(Redirect::to(&format!("/admin/tags?q={q}&saved=1")).into_response())
}
