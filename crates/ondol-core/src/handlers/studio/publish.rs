use axum::extract::State;
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use serde::{Deserialize, Serialize};
use tower_sessions::Session;

use crate::handlers::{page_context, render};
use crate::error::Result;
use crate::AppState;
use super::*;

// ── /studio/{id}/publish — 발행 ───────────────────────────────────
#[derive(Serialize, sqlx::FromRow)]
struct BoardOpt {
    slug: String,
    name: String,
}

pub async fn publish(
    State(state): State<AppState>,
    session: Session,
    StudioProject { user, project }: StudioProject,
    axum::extract::Query(asked): axum::extract::Query<ReaderRefused>,
) -> Result<Response> {
    let id = project.id;
    let boards = sqlx::query_as::<_, BoardOpt>("SELECT slug, name FROM boards WHERE audience = 'site' ORDER BY id")
        .fetch_all(&state.pool)
        .await?;
    let (sections, chars): (i64, i64) = sqlx::query_as(
        "SELECT COUNT(*), COALESCE(SUM(char_count),0)::bigint FROM book_nodes WHERE project_id=$1 AND kind='section'",
    )
    .bind(id)
    .fetch_one(&state.pool)
    .await?;
    // 발행 전 미회수 복선 경고(§3.5)
    let open_threads: Vec<String> = sqlx::query_scalar(
        "SELECT label FROM book_threads WHERE project_id=$1 AND status='open' ORDER BY id",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;
    let ui = crate::handlers::ui_lang(&state, &session).await;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    if asked.changed.is_some() {
        let now = shelf_text(&ui, project.status == "published", project.published_upto);
        let wanted = shelf_text(&ui, asked.public.is_some(), read_upto(&asked.upto));
        let text = crate::i18n::translate(&ui, "st.reader_changed_body").replace("{now}", &now).replace("{wanted}", &wanted);
        ctx.insert("reader_changed", &text);
    }
    ctx.insert("project", &project);
    ctx.insert("boards", &boards);
    ctx.insert("sections", &sections);
    ctx.insert("total_chars", &chars);
    ctx.insert("open_threads", &open_threads);
    ctx.insert("studio_screen", "publish");
    Ok(render(&state, "studio/publish.html", &ctx)?.into_response())
}

#[derive(Deserialize)]
pub struct ExportQuery {
    /// 지정 시 그 장만 내보낸다(D-107 — 장 단위 외부 검토·백업용).
    #[serde(default)]
    pub chapter: Option<i64>,
}

/// GET .../export/markdown[?chapter=id] — 전문(또는 장 하나) 마크다운 다운로드.
pub async fn export_markdown(
    State(state): State<AppState>,
    StudioProject { project, .. }: StudioProject,
    axum::extract::Query(q): axum::extract::Query<ExportQuery>,
) -> Result<Response> {
    let id = project.id;
    let (title, md) = match q.chapter {
        Some(chap) => match crate::book::compile_chapter_markdown(&state.pool, id, chap).await? {
            Some((ctitle, md)) => (format!("{} - {ctitle}", project.title), md),
            None => return Ok(Redirect::to(&format!("/studio/{id}/outline")).into_response()),
        },
        None => crate::book::compile_markdown(&state.pool, id).await?,
    };
    let fname =
        percent_encoding::utf8_percent_encode(&format!("{title}.md"), percent_encoding::NON_ALPHANUMERIC)
            .to_string();
    Ok((
        [
            (axum::http::header::CONTENT_TYPE, "text/markdown; charset=utf-8".to_string()),
            (
                axum::http::header::CONTENT_DISPOSITION,
                format!("attachment; filename*=UTF-8''{fname}"),
            ),
        ],
        md,
    )
        .into_response())
}

/// GET .../export/print — 인쇄 최적화 HTML(브라우저에서 PDF로 저장).
pub async fn export_print(
    State(state): State<AppState>,
    session: Session,
    StudioProject { user, project }: StudioProject,
) -> Result<Response> {
    let id = project.id;
    #[derive(Serialize, sqlx::FromRow)]
    struct PNode {
        kind: String,
        title: String,
        content: String,
    }
    let nodes = sqlx::query_as::<_, PNode>(
        "SELECT kind, title, content FROM book_nodes WHERE project_id=$1 ORDER BY order_index",
    )
    .bind(id)
    .fetch_all(&state.pool)
    .await?;
    let mut ctx = page_context(&state, &session, &Some(user)).await?;
    ctx.insert("project", &project);
    ctx.insert("nodes", &nodes);
    Ok(render(&state, "studio/print.html", &ctx)?.into_response())
}

/// Typst 마크업에 안전하게 텍스트를 넣기 위해 문자열 리터럴 `#"..."`로 감싼다(특수문자 무해화).
fn typst_text(s: &str) -> String {
    let cleaned = s
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace(['\n', '\r'], " ");
    format!("#\"{cleaned}\"")
}

async fn build_typst(pool: &sqlx::PgPool, project_id: i64) -> Result<(String, String)> {
    let (title,): (String,) = sqlx::query_as("SELECT title FROM book_projects WHERE id=$1").bind(project_id).fetch_one(pool).await?;
    let nodes: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT kind, title, content FROM book_nodes WHERE project_id=$1 ORDER BY order_index",
    ).bind(project_id).fetch_all(pool).await?;
    let mut s = String::from("#set page(numbering: \"1\")\n#set par(justify: true)\n#set text(size: 11pt)\n");
    s.push_str(&format!("#align(center)[#text(22pt, weight: \"bold\")[{}]]\n#v(2em)\n", typst_text(&title)));
    for (kind, t, content) in &nodes {
        if kind == "chapter" {
            s.push_str(&format!("#pagebreak(weak: true)\n#heading(level: 1)[{}]\n", typst_text(t.trim())));
        } else {
            s.push_str(&format!("#heading(level: 2)[{}]\n", typst_text(t.trim())));
            for para in crate::domain::text::normalize_newlines(content).split("\n\n") {
                let p = para.trim();
                if !p.is_empty() {
                    s.push_str(&format!("{}\n\n", typst_text(p)));
                }
            }
        }
    }
    Ok((title, s))
}

/// Typst CLI로 책 PDF 바이트를 생성. 미설치/실패 시 None(호출부가 폴백 처리).
/// export_pdf(다운로드)와 publish_board(첨부) 양쪽에서 재사용.
/// CLI 경로는 `Config.typst_bin`(TYPST_BIN)으로 주입 — env 직접 읽기 금지 (IoC, D-090).
async fn render_pdf(state: &AppState, project_id: i64) -> Option<(String, Vec<u8>)> {
    let pool = &state.pool;
    let bin = &state.config.typst_bin;
    let available = tokio::process::Command::new(bin).arg("--version").output().await.map(|o| o.status.success()).unwrap_or(false);
    if !available {
        return None;
    }
    let (title, src) = build_typst(pool, project_id).await.ok()?;
    let dir = std::env::temp_dir().join(format!("ondol-typst-{}", uuid::Uuid::new_v4()));
    let _ = tokio::fs::create_dir_all(&dir).await;
    let typ = dir.join("book.typ");
    let pdf = dir.join("book.pdf");
    let result: std::result::Result<Vec<u8>, String> = async {
        tokio::fs::write(&typ, src.as_bytes()).await.map_err(|e| e.to_string())?;
        let out = tokio::process::Command::new(bin).arg("compile").arg(&typ).arg(&pdf).output().await.map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).into_owned());
        }
        tokio::fs::read(&pdf).await.map_err(|e| e.to_string())
    }
    .await;
    let _ = tokio::fs::remove_dir_all(&dir).await;
    match result {
        Ok(bytes) => Some((title, bytes)),
        Err(e) => {
            tracing::warn!("[studio] Typst PDF 실패(project {project_id}): {e}");
            None
        }
    }
}

/// GET .../export/pdf — Typst CLI로 서버 PDF 생성. 미설치/실패 시 인쇄 HTML로 폴백(의존성 0).
pub async fn export_pdf(
    State(state): State<AppState>,
    StudioProject { project, .. }: StudioProject,
) -> Result<Response> {
    let id = project.id;
    match render_pdf(&state, id).await {
        Some((title, bytes)) => {
            let fname = percent_encoding::utf8_percent_encode(&format!("{title}.pdf"), percent_encoding::NON_ALPHANUMERIC).to_string();
            Ok((
                [
                    (axum::http::header::CONTENT_TYPE, "application/pdf".to_string()),
                    (axum::http::header::CONTENT_DISPOSITION, format!("attachment; filename*=UTF-8''{fname}")),
                ],
                bytes,
            ).into_response())
        }
        // Typst 미설치/실패 시 인쇄용 HTML(브라우저 PDF로 저장)로 폴백(의존성 0).
        None => Ok(Redirect::to(&format!("/studio/{id}/export/print?pdf=unavailable")).into_response()),
    }
}

#[derive(Deserialize)]
pub struct PublishBoard {
    pub board: String,
}

/// POST .../publish/board — 요약본 게시글(초안) + 전문 md 첨부로 게시판 발행.
pub async fn publish_board(
    State(state): State<AppState>,
    StudioProject { user, project }: StudioProject,
    Form(form): Form<PublishBoard>,
) -> Result<Redirect> {
    let id = project.id;
    // 게시판 쓰기 레벨 검사 (D-138) — 예전에는 boards.write_level 을 보지 않아 Studio 권한만으로
    // 쓰기 제한 게시판에 글을 넣을 수 있었다. 같은 저장소의 ai::compose 는 정확히 검사하고 있다.
    let Some((board_id, write_level)): Option<(i64, i64)> =
        sqlx::query_as("SELECT id, write_level FROM boards WHERE slug=$1 AND audience = 'site'").bind(form.board.trim()).fetch_optional(&state.pool).await?
    else {
        return Ok(Redirect::to(&format!("/studio/{id}/publish")));
    };
    if user.level < write_level {
        tracing::warn!(project = id, board = %form.board.trim(), write_level, "발행 거부 — 게시판 쓰기 레벨 미달");
        return Ok(Redirect::to(&format!("/studio/{id}/publish?error=board_denied")));
    }
    // 요약본 본문(게시글) — 전체 전문은 첨부로.
    let (title, html) = crate::book::compile_board_html(&state.pool, id).await?;
    let content = crate::handlers::post::sanitize_html(&html);
    let post_id: i64 = sqlx::query_scalar(
        "INSERT INTO posts (board_id, user_id, title, content, is_draft) VALUES ($1,$2,$3,$4,true) RETURNING id",
    )
    .bind(board_id)
    .bind(user.id)
    .bind(&title)
    .bind(&content)
    .fetch_one(&state.pool)
    .await?;
    // 전문 마크다운을 첨부로 저장 — 정식 업로드 파일이므로 FileStore 경유(D-082/D-086).
    // 저장 실패는 조용히 넘기지 않고 전파한다(첨부 없는 발행글이 소리 없이 생기는 것 방지).
    let (_, md) = crate::book::compile_markdown(&state.pool, id).await?;
    let dir = format!("{}/attach", form.board.trim());
    let stored = format!("{dir}/{}.md", uuid::Uuid::new_v4());
    state.files.save(&stored, md.as_bytes()).await?;
    sqlx::query(
        "INSERT INTO attachments (post_id, filename, stored_name, size) VALUES ($1,$2,$3,$4)",
    )
    .bind(post_id)
    .bind(format!("{title}.md"))
    .bind(&stored)
    .bind(md.len() as i64)
    .execute(&state.pool)
    .await?;
    // 전문 PDF도 첨부(Typst 설치 시, §D "전문=PDF+md"). 렌더 미설치/실패면 md만(graceful).
    if let Some((_, pdf)) = render_pdf(&state, id).await {
        let stored_pdf = format!("{dir}/{}.pdf", uuid::Uuid::new_v4());
        state.files.save(&stored_pdf, &pdf).await?;
        sqlx::query(
            "INSERT INTO attachments (post_id, filename, stored_name, size) VALUES ($1,$2,$3,$4)",
        )
        .bind(post_id)
        .bind(format!("{title}.pdf"))
        .bind(&stored_pdf)
        .bind(pdf.len() as i64)
        .execute(&state.pool)
        .await?;
    }
    record_export(&state, id, "board", &post_id.to_string()).await;
    // 임시저장 초안으로 — 게시판 편집에서 최종 검토·발행(자동 게시 X).
    // 초안을 만든 것뿐이라 책 상태는 그대로 둔다 — 'published' 는 독자에게 공개한다는 뜻이다 (D-149).
    Ok(Redirect::to(&format!("/post/{post_id}/edit")))
}

#[derive(Deserialize)]
pub struct ReaderForm {
    /// 체크되면 리더 공개(status='published'), 없으면 비공개로 되돌린다.
    #[serde(default)]
    pub public: Option<String>,
    /// 공개할 절 수(연재분). 비우면 제한 없음(완성 구간 전체), 0 이면 표지와 목차만.
    #[serde(default)]
    pub upto: String,
    /// 화면을 그릴 때의 공개 여부("1"·"0")와 공개 절 수 — 지금 값과 다르면 저장하지 않고 다시 묻는다 (D-332).
    #[serde(default)]
    pub was_public: Option<String>,
    #[serde(default)]
    pub was_upto: Option<String>,
}

/// 저장하지 않고 돌아온 발행 화면 — 저장하려던 값을 함께 받는다.
#[derive(Deserialize)]
pub struct ReaderRefused {
    #[serde(default)]
    pub changed: Option<String>,
    #[serde(default)]
    pub public: Option<String>,
    #[serde(default)]
    pub upto: String,
}

/// 빈 값·음수·숫자 아님 = 제한 없음(NULL). 0 은 0 이다 — 화면이 "공개한 회차 없음(0)"이라고 말하므로
/// 그대로 저장했을 때 전체 공개로 바뀌면 안 된다 (D-328).
fn read_upto(text: &str) -> Option<i64> {
    text.trim().parse().ok().filter(|n| *n >= 0)
}

/// 공개 설정 한 줄 — "공개, 절 3개까지".
fn shelf_text(ui: &str, public: bool, upto: Option<i64>) -> String {
    let word = |key| crate::i18n::translate(ui, key);
    let range = match upto {
        Some(n) => word("st.reader_sum_upto").replace("{n}", &n.to_string()),
        None => word("st.reader_sum_all"),
    };
    word(if public { "st.reader_sum_public" } else { "st.reader_sum_private" }).replace("{range}", &range)
}

/// POST /studio/{id}/publish/reader — 리더(`/books/{id}`) 공개 여부·범위 설정 (D-149).
///
/// 발행 버튼(게시판/위키)이 곧 "원고 전부 공개"가 되던 것을 분리한다. 여기서 끄면
/// 다시 비공개가 되고(예전에는 비공개로 되돌릴 수단이 아예 없었다), 연재분 경계도 정한다.
pub async fn publish_reader(
    State(state): State<AppState>,
    StudioProject { project, .. }: StudioProject,
    Form(form): Form<ReaderForm>,
) -> Result<Redirect> {
    let id = project.id;
    let public = form.public.is_some();
    let upto = read_upto(&form.upto);
    let seen = form.was_public.as_deref().zip(form.was_upto.as_deref()).map(|(public, upto)| (public == "1", read_upto(upto)));
    if seen.is_none() {
        tracing::warn!(project = id, "공개 설정 폼에 was_public·was_upto 가 없다 — 그사이 바뀐 값을 덮어쓸 수 있다(발행 템플릿을 덮어쓴 테마)");
    }
    // 공개를 끌 때는 발행 상태만 되돌린다 — 원고(status='drafted')는 그대로 둔다.
    let new_status = if public { "published" } else { "drafted" };
    // 견주는 일과 쓰는 일을 한 문장에서 한다 — 그 사이에 예약이 실행되거나 목차가 바뀌어도 덮어쓰지 않는다.
    // 이미 보내는 값과 같으면 그대로 된다(두 번 누른 저장).
    let saved = sqlx::query(
        "UPDATE book_projects SET status=$2, published_upto=$3
          WHERE id=$1 AND ($4::boolean IS NULL
             OR ((status='published') = $4 AND published_upto IS NOT DISTINCT FROM $5)
             OR ((status='published') = $6 AND published_upto IS NOT DISTINCT FROM $3))",
    )
    .bind(id)
    .bind(new_status)
    .bind(upto)
    .bind(seen.map(|s| s.0))
    .bind(seen.and_then(|s| s.1))
    .bind(public)
    .execute(&state.pool)
    .await?;
    if saved.rows_affected() == 0 {
        let public = if public { "&public=1" } else { "" };
        let upto = upto.map(|n| n.to_string()).unwrap_or_default();
        return Ok(Redirect::to(&format!("/studio/{id}/publish?changed=1{public}&upto={upto}")));
    }
    Ok(Redirect::to(&format!("/studio/{id}/publish")))
}

/// 내보내기 이력(book_exports) 기록 — 실패해도 발행을 막지 않는다(best-effort, 이력일 뿐).
/// 단 침묵하지 않고 로그로 드러낸다 (D-101 원칙).
async fn record_export(state: &crate::AppState, project_id: i64, format: &str, r: &str) {
    if let Err(e) = sqlx::query("INSERT INTO book_exports (project_id, format, ref) VALUES ($1,$2,$3)")
        .bind(project_id)
        .bind(format)
        .bind(r)
        .execute(&state.pool)
        .await
    {
        tracing::error!("[studio] 내보내기 이력 기록 실패(project {project_id}, {format}): {e}");
    }
}

/// POST .../publish/serial — 장별 연재: 각 장을 게시판 **초안 글 1개씩**으로(전문 포함). 자동 게시 X.
pub async fn publish_serial(
    State(state): State<AppState>,
    session: Session,
    StudioProject { user, project }: StudioProject,
    Form(form): Form<PublishBoard>,
) -> Result<Redirect> {
    let id = project.id;
    // 게시판 쓰기 레벨 검사 (D-138) — publish_board 와 같은 규칙
    let Some((board_id, write_level)): Option<(i64, i64)> =
        sqlx::query_as("SELECT id, write_level FROM boards WHERE slug=$1 AND audience = 'site'").bind(form.board.trim()).fetch_optional(&state.pool).await?
    else { return Ok(Redirect::to(&format!("/studio/{id}/publish"))); };
    if user.level < write_level {
        tracing::warn!(project = id, board = %form.board.trim(), write_level, "연재 발행 거부 — 게시판 쓰기 레벨 미달");
        return Ok(Redirect::to(&format!("/studio/{id}/publish?error=board_denied")));
    }

    let ui = crate::handlers::ui_lang(&state, &session).await;
    let (book_title, chapters) = crate::book::compile_chapters(&state.pool, id).await?;
    let mut n = 0i64;
    for (i, (chap_title, html)) in chapters.iter().enumerate() {
        if html.trim().is_empty() { continue; }
        let ep = crate::i18n::translate(&ui, "st.pub_episode").replace("{n}", &(i + 1).to_string());
        let title = format!("{book_title} ({ep}) {chap_title}");
        let content = crate::handlers::post::sanitize_html(html);
        let post_id: i64 = sqlx::query_scalar(
            "INSERT INTO posts (board_id, user_id, title, content, is_draft) VALUES ($1,$2,$3,$4,true) RETURNING id",
        ).bind(board_id).bind(user.id).bind(&title).bind(&content).fetch_one(&state.pool).await?;
        record_export(&state, id, "serial", &post_id.to_string()).await;
        n += 1;
    }
    // 연재는 글이 여러 개 → 해당 게시판 목록으로(모두 초안, 검토 후 발행). 책 상태는 그대로다.
    Ok(Redirect::to(&format!("/board/{}?published={n}", form.board.trim())))
}

/// POST .../publish/wiki — 위키 발행: 색인 1개 + 장별 문서. 제목 충돌 시 갱신(자동 노출 X, 검토 후).
///
/// **위키 기능이 켜져 있을 때만 존재한다** (D-163) — 스튜디오가 위키를 아는 유일한 지점이다.
/// 위키 없이 스튜디오만 쓰는 파생 사이트에서는 이 발행 경로 자체가 사라진다.
#[cfg(feature = "wiki")]
pub async fn publish_wiki(
    State(state): State<AppState>,
    session: Session,
    StudioProject { user, project }: StudioProject,
) -> Result<Redirect> {
    let id = project.id;
    let ui = crate::handlers::ui_lang(&state, &session).await;
    let toc = crate::i18n::translate(&ui, "st.pub_toc");
    let (book_title, chapters) = crate::book::compile_chapters(&state.pool, id).await?;

    // 위키 권한 검사 (D-138) — 예전에는 `wiki_pages`에 직접 upsert 해서 잠금·레벨·승인(D-047)·
    // 금지어·리비전 5종을 전부 우회했다. Studio 권한만으로 잠긴 문서를 이력 없이 덮어쓸 수 있었다.
    // 발행은 여러 문서를 한 번에 쓰므로, **하나라도 쓸 수 없으면 전체를 중단**한다(부분 발행 방지).
    let wiki_user = Some(user.clone());
    let is_wiki_manager = crate::handlers::wiki::can_manage_wiki(&wiki_user);
    // 승인 워크플로가 켜져 있는데 위키 관리 권한이 없으면, 책 전체를 대기 리비전으로 만드는 것은
    // 의미가 없으므로 발행 자체를 거부한다.
    if !is_wiki_manager && crate::handlers::wiki::approval_required(&state).await? {
        return Ok(Redirect::to(&format!("/studio/{id}/publish?error=wiki_approval")));
    }
    let mut targets: Vec<String> = vec![book_title.clone()];
    for (chap_title, _) in &chapters {
        targets.push(format!("{book_title}: {chap_title}"));
    }
    for t in &targets {
        let row: Option<(bool,)> =
            sqlx::query_as("SELECT is_locked FROM wiki_pages WHERE title = $1")
                .bind(t)
                .fetch_optional(&state.pool)
                .await?;
        let exists = row.is_some();
        let locked = row.map(|r| r.0).unwrap_or(false);
        if !crate::handlers::wiki::may_save(&state, &wiki_user, exists, locked).await? {
            tracing::warn!(project = id, page = %t, locked, "위키 발행 거부 — 문서 저장 권한 없음");
            return Ok(Redirect::to(&format!("/studio/{id}/publish?error=wiki_denied")));
        }
    }
    // 금지어 (D-021) — 일반 위키 편집과 같은 규칙
    let banned = crate::handlers::setting_value(&state, "banned_words", "").await?;
    let mut bodies: Vec<&str> = vec![&book_title];
    for (chap_title, html) in &chapters {
        bodies.push(chap_title);
        bodies.push(html);
    }
    if crate::handlers::find_banned_word(&banned, &bodies).is_some() {
        return Ok(Redirect::to(&format!("/studio/{id}/publish?error=wiki_banned")));
    }
    // 색인 페이지: 장 제목을 [[위키링크]]로
    let mut index = format!("<p>{}</p>\n<h3>{toc}</h3>\n<ul>\n", crate::handlers::post::sanitize_html(&project.synopsis));
    for (chap_title, _) in &chapters {
        let page = format!("{book_title}: {chap_title}");
        index.push_str(&format!("<li>[[{}]]</li>\n", page));
    }
    index.push_str("</ul>\n");
    // 저장은 일반 위키 편집과 같은 유스케이스를 탄다 (D-138) — 리비전이 기록되므로
    // 발행이 남의 문서를 덮어써도 되돌릴 수 있다. 직접 upsert 하던 시절엔 이력이 남지 않았다.
    let editor_name = user.nickname.clone();
    let editor_id = user.id;
    let upsert = |title: String, content: String| {
        let state = state.clone();
        let editor_name = editor_name.clone();
        async move {
            crate::handlers::wiki::save_via_service(
                &state,
                crate::application::wiki::SaveRequest {
                    title,
                    content,
                    editor_id: Some(editor_id),
                    editor_name,
                    comment: "studio publish".to_string(),
                },
            )
            .await
        }
    };
    // 발행 본문 저장은 이력과 달리 실패를 삼키면 챕터가 조용히 누락된 채 published가 된다 → 전파(500)
    upsert(book_title.clone(), crate::handlers::post::sanitize_html(&index)).await?;
    for (chap_title, html) in &chapters {
        let page = format!("{book_title}: {chap_title}");
        upsert(page, crate::handlers::post::sanitize_html(html)).await?;
    }
    record_export(&state, id, "wiki", &book_title).await;
    sqlx::query("UPDATE book_projects SET status='published' WHERE id=$1").bind(id).execute(&state.pool).await?;
    // 위키 색인 문서로 이동(검토).
    let enc = percent_encoding::utf8_percent_encode(&book_title, percent_encoding::NON_ALPHANUMERIC).to_string();
    Ok(Redirect::to(&format!("/wiki/{enc}")))
}

