use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, DatabaseConnection,
    EntityTrait, PaginatorTrait, QueryFilter, Statement, TransactionTrait,
};

use crate::entities::{board_groups, boards, menus, site_settings, users};

/// 임베드된 마이그레이션 파일들(migrations/NNNN_*.sql). 파일명 순서대로 적용된다 (D-073).
static MIGRATIONS: include_dir::Dir<'_> =
    include_dir::include_dir!("$CARGO_MANIFEST_DIR/migrations");

/// 마이그레이션 → 필요한 Cargo feature (D-163).
///
/// 선택 도메인의 스키마는 그 기능이 켜져 있을 때만 적용된다. 꺼져 있으면 **적용 이력도
/// 남기지 않으므로**, 나중에 기능을 켜면 그때 만들어진다(건너뛴 게 아니라 아직 안 한 것).
///
/// 뼈대는 여러 서비스의 베이스다(D-026) — 블로그 하나 만드는 파생 사이트가 `book_plot_beats`·
/// `shop_cart`·`reservation_seats` 를 강제로 떠안을 이유가 없다. 스키마 비용은 feature flag
/// 만으로는 못 줄이고 **마이그레이션까지 갈라야** 준다.
fn required_feature(version: &str) -> Option<&'static str> {
    // 파일명 접두사로 판정한다 — 새 도메인 마이그레이션을 추가할 때 여기 한 줄만 늘리면 된다.
    const MAP: &[(&str, &str)] = &[
        ("0000a_shop", "shop"),
        ("0000b_wiki", "wiki"),
        ("0000c_studio", "studio"),
        ("0016a_shop", "shop"),
        ("0016b_reserve", "reserve"),
        ("0017a_shop", "shop"),
        ("0017c_studio", "studio"),
        ("0017d_wiki", "wiki"),
        // baseline 분리 이전에 도메인별로 추가돼 있던 것들
        ("0002_writing_lang", "studio"),
        ("0004_reservations", "reserve"),
        ("0005_studio_lifecycle", "studio"),
        ("0006_canon_provenance", "studio"),
        ("0007_critiques", "studio"),
        ("0008_book_media", "studio"),
        ("0009_stay_reservations", "reserve"),
        ("0010_payments", "shop"),
        ("0011_grade_prices", "reserve"),
        ("0015_order_points_snapshot", "shop"),
        ("0019_option_soft_delete", "shop"),
        ("0023_book_published_upto", "studio"),
        ("0027_model_derived_guardrails", "studio"),
        ("0029_chat", "chat"),
        ("0031a_chat", "chat"),
        ("0035_chat_friends", "chat"),
        ("0036_chat_reports", "chat"),
        ("0037_chat_messages_phase2", "chat"),
        ("0038_chat_participant_settings", "chat"),
        // D-201 때 누락됐던 항목 — 없으면 chat 기능이 꺼져도 이 마이그레이션이 항상 실행된다.
        ("0039_chat_invites_channels", "chat"),
        ("0040_chat_reports_system_flag", "chat"),
        ("0041_chat_push_deliveries", "chat"),
        ("0042_chat_conversation_avatar", "chat"),
        ("0057_studio_outdated_summaries", "studio"),
        ("0058_studio_drafts", "studio"),
        ("0059_studio_ai_visibility", "studio"),
        ("0060_studio_ai_hidden_seq", "studio"),
        ("0061_studio_proposals", "studio"),
        ("0062_studio_proposal_runs", "studio"),
        ("0063_studio_relations", "studio"),
        ("0064_studio_reports", "studio"),
        ("0066_studio_report_hidden_seq", "studio"),
    ];
    MAP.iter().find(|(p, _)| version.starts_with(p)).map(|(_, f)| *f)
}

/// 이 빌드에서 해당 기능이 켜져 있는지.
fn feature_enabled(feature: &str) -> bool {
    match feature {
        "shop" => cfg!(feature = "shop"),
        "studio" => cfg!(feature = "studio"),
        "reserve" => cfg!(feature = "reserve"),
        "wiki" => cfg!(feature = "wiki"),
        "chat" => cfg!(feature = "chat"),
        // 모르는 이름은 **켜진 것으로 본다** — 오타로 스키마가 조용히 빠지는 쪽이 더 위험하다.
        other => {
            tracing::warn!("마이그레이션 게이트에 알 수 없는 feature '{other}' — 적용을 강행한다");
            true
        }
    }
}

/// 버전드 스키마 마이그레이션 러너 (D-073, 기존 raw DDL·D-004 대체).
/// - `schema_migrations`에 적용 이력을 기록하고, 미적용 파일만 **트랜잭션 단위**로 실행한다.
/// - 기준선 `0000_baseline.sql`은 전부 `IF NOT EXISTS`라 기존 배포 DB에 재실행돼도 무해
///   (그 DB엔 스키마가 이미 있으므로 no-op 후 v0으로 마킹됨) → 별도 흡수 절차 불필요.
pub async fn migrate(db: &DatabaseConnection) -> anyhow::Result<()> {
    db.execute_unprepared(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version TEXT PRIMARY KEY,
            applied_at TIMESTAMPTZ NOT NULL DEFAULT now()
        )",
    )
    .await?;
    let backend = db.get_database_backend();
    // 파일명 오름차순(0000, 0001, …)으로 안정 정렬 후 미적용분만 적용.
    let mut files: Vec<_> = MIGRATIONS
        .files()
        .filter(|f| f.path().extension().is_some_and(|e| e == "sql"))
        .collect();
    files.sort_by_key(|f| f.path().to_path_buf());
    for f in files {
        let version = f
            .path()
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_string();
        if version.is_empty() {
            continue;
        }
        let already = db
            .query_one(Statement::from_sql_and_values(
                backend,
                "SELECT version FROM schema_migrations WHERE version = $1",
                [version.clone().into()],
            ))
            .await?;
        if already.is_some() {
            continue;
        }
        // 꺼진 도메인의 스키마는 만들지 않는다 (D-163). 이력도 남기지 않아, 나중에
        // 기능을 켜면 그때 적용된다.
        if let Some(f) = required_feature(&version) {
            if !feature_enabled(f) {
                tracing::debug!("마이그레이션 {version} 건너뜀 — feature '{f}' 꺼짐");
                continue;
            }
        }
        let sql = f
            .contents_utf8()
            .ok_or_else(|| anyhow::anyhow!("migration {version}: UTF-8 아님"))?;
        // DDL은 Postgres에서 트랜잭션 안전 → 파일 전체를 원자적으로 적용하고 버전을 기록.
        let txn = db.begin().await?;
        txn.execute_unprepared(sql).await?;
        txn.execute(Statement::from_sql_and_values(
            backend,
            "INSERT INTO schema_migrations (version) VALUES ($1)",
            [version.clone().into()],
        ))
        .await?;
        txn.commit().await?;
        tracing::info!(target: "ondol_core::db", "마이그레이션 적용: {version}");
    }
    Ok(())
}

pub async fn init(db: &DatabaseConnection, default_lang: &str) -> anyhow::Result<()> {
    // 스키마는 버전드 마이그레이션 러너로 적용한다(D-073). migrations/*.sql 참고.
    migrate(db).await?;

    // pgvector(임베딩 RAG, D-070 §6 2차) — **있을 때만** 활성. alpine 등 미설치 환경에선
    // 확장 생성이 실패하므로 별도로 실행하고 오류를 무시한다(키워드 RAG로 폴백, 기동은 정상).
    // 차원 768 = nomic-embed-text 기준. 다른 임베더면 파생 시 조정.
    #[cfg(feature = "studio")]
    let _ = db.execute_unprepared("CREATE EXTENSION IF NOT EXISTS vector").await;
    #[cfg(feature = "studio")]
    let _ = db
        .execute_unprepared(
            "CREATE TABLE IF NOT EXISTS book_embeddings (
                node_id BIGINT PRIMARY KEY REFERENCES book_nodes(id) ON DELETE CASCADE,
                embedding vector(768)
            )",
        )
        .await;

    // pg_trgm(통합검색 가속, D-083) — `ILIKE '%q%'` 검색이 순차 스캔 대신 GIN 트라이그램
    // 인덱스를 타게 한다(실측: 2만 글 기준 검색 p50 639ms → 인덱스 후 재측정, D-074 측정 우선).
    // contrib 확장이라 대부분의 환경에 있지만, 없으면 조용히 건너뛴다(검색은 느리지만 동작).
    let _ = db.execute_unprepared("CREATE EXTENSION IF NOT EXISTS pg_trgm").await;
    for stmt in [
        "CREATE INDEX IF NOT EXISTS idx_posts_title_trgm ON posts USING gin (title gin_trgm_ops)",
        "CREATE INDEX IF NOT EXISTS idx_posts_content_trgm ON posts USING gin (content gin_trgm_ops)",
    ] {
        let _ = db.execute_unprepared(stmt).await;
    }
    #[cfg(feature = "wiki")]
    for stmt in [
        "CREATE INDEX IF NOT EXISTS idx_wiki_pages_title_trgm ON wiki_pages USING gin (title gin_trgm_ops)",
        "CREATE INDEX IF NOT EXISTS idx_wiki_pages_content_trgm ON wiki_pages USING gin (content gin_trgm_ops)",
    ] {
        let _ = db.execute_unprepared(stmt).await;
    }

    seed(db, default_lang).await
}

/// 최초 기동 시드 — 관리자 계정(D-027)·기본 그룹/게시판/메뉴·약관 페이지·site_settings 기본값.
/// 전부 멱등(비어 있을 때만/키 없을 때만 삽입)이라 재기동·다중 인스턴스 순차 기동에 안전하다.
/// 시드는 SeaORM(단순 쿼리 경로)으로 수행한다.
///
/// 단계마다 함수 하나다(D-286) — 파생 사이트를 시작하는 사람이 "코어가 무엇을 심는가"를
/// 이 목록만 읽고 알 수 있어야 한다(D-026). 순서는 의존 순서다(게시판은 그룹 뒤, 메뉴는 게시판 뒤).
async fn seed(db: &DatabaseConnection, default_lang: &str) -> anyhow::Result<()> {
    seed_admin(db).await?;
    seed_groups_and_boards(db, default_lang).await?;
    seed_menus(db, default_lang).await?;
    #[cfg(feature = "chat")]
    seed_app_client(db).await?;
    seed_pages(db, default_lang).await?;
    seed_settings(db).await
}

/// 관리자 계정 (D-027) — 최초 1회. 이미 있으면 기본 비밀번호(admin123) 잔존만 경고한다.
async fn seed_admin(db: &DatabaseConnection) -> anyhow::Result<()> {
    if users::Entity::find().count(db).await? == 0 {
        // 관리자 초기 비밀번호 (D-027): ADMIN_INITIAL_PASSWORD 미설정 시 랜덤 생성해
        // 최초 1회만 콘솔에 출력한다 — 고정 비밀번호(admin123)가 배포본에 남는 것을 방지
        let (password, generated) = match std::env::var("ADMIN_INITIAL_PASSWORD") {
            Ok(p) if !p.trim().is_empty() => (p.trim().to_string(), false),
            _ => (uuid::Uuid::new_v4().simple().to_string()[..16].to_string(), true),
        };
        users::ActiveModel {
            username: Set("admin".to_string()),
            password_hash: Set(bcrypt::hash(&password, bcrypt::DEFAULT_COST)?),
            password_set_at: Set(Some(chrono::Utc::now().fixed_offset())),
            nickname: Set("관리자".to_string()),
            email: Set("admin@example.com".to_string()),
            is_admin: Set(true),
            level: Set(10),
            point: Set(0),
            ..Default::default()
        }
        .insert(db)
        .await?;
        if generated {
            // 설치 마법사 (D-124): 비밀번호가 랜덤 생성된 최초 기동만 발동한다.
            // ADMIN_INITIAL_PASSWORD 명시(CI/E2E/의도적 구성) 시에는 마법사를 띄우지 않는다.
            site_settings::ActiveModel {
                key: Set("setup_pending".to_string()),
                value: Set("1".to_string()),
            }
            .insert(db)
            .await?;
            println!("=============================================================");
            println!("  최초 관리자 계정 생성: admin / {password}");
            println!("  이 비밀번호는 지금만 표시됩니다.");
            println!("  브라우저로 접속하면 초기 설정 마법사(/setup)가 열립니다 —");
            println!("  위 비밀번호로 인증한 뒤 사이트명과 새 비밀번호를 정하세요.");
            println!("=============================================================");
        }
    } else if let Some(admin) = users::Entity::find()
        .filter(users::Column::Username.eq("admin"))
        .one(db)
        .await?
    {
        // 과거 시드(admin123)가 그대로면 기동 때마다 경고
        if bcrypt::verify("admin123", &admin.password_hash).unwrap_or(false) {
            tracing::warn!("[경고] admin 비밀번호가 기본값(admin123)입니다. /profile에서 즉시 변경하세요.");
        }
    }
    Ok(())
}

/// 기본 그룹(안내·커뮤니티) + 게시판(notice/free/qna) — 비어 있을 때만, 설치 언어로.
async fn seed_groups_and_boards(db: &DatabaseConnection, default_lang: &str) -> anyhow::Result<()> {
    // 번역 행은 sqlx 경로(handlers::localize)로 쓴다 — SeaORM 커넥션이 감싸고 있는
    // **같은 풀**을 꺼내 쓴다. 시드하려고 커넥션 풀을 하나 더 만들 이유가 없다.
    let pool = db.get_postgres_connection_pool();
    // 시드가 넣는 이름표는 **운영자가 지은 것이 아니라 우리가 넣는 초기값**이다 (D-236).
    // 그래서 설치 시점의 기본 언어로 번역해 넣는다 — 그러지 않으면 3언어 사이트인데
    // 게시판·메뉴만 영원히 한국어로 남는다. 설치 후 운영자가 고치면 그때부터는 운영자 것이다.
    let t = |k: &str| crate::i18n::translate(default_lang, k);

    if board_groups::Entity::find().count(db).await? == 0 {
        for (key, order) in [("seed.group.guide", 1), ("seed.group.community", 2)] {
            let g = board_groups::ActiveModel {
                name: Set(t(key)),
                sort_order: Set(order),
                ..Default::default()
            }
            .insert(db)
            .await?;
            // 우리가 넣은 이름은 카탈로그에 3언어가 다 있다 — 운영자가 손으로 쓸 이유가 없다 (D-244)
            crate::handlers::localize::seed_group_langs(pool, g.id, key).await?;
        }
    }

    if boards::Entity::find().count(db).await? == 0 {
        let groups = board_groups::Entity::find().all(db).await?;
        let gid = |name: &str| groups.iter().find(|g| g.name == name).map(|g| g.id);
        // (slug, 이름키, 설명키, 그룹키, 카테고리키, 쓰기레벨)
        for (slug, name, desc, group, cats, write_level) in [
            ("notice", "seed.board.notice_name", "seed.board.notice_desc", "seed.group.guide", "", 10),
            ("free", "seed.board.free_name", "seed.board.free_desc", "seed.group.community", "seed.board.free_cats", 2),
            ("qna", "seed.board.qna_name", "seed.board.qna_desc", "seed.group.community", "seed.board.qna_cats", 2),
        ] {
            boards::ActiveModel {
                slug: Set(slug.to_string()),
                name: Set(t(name)),
                description: Set(t(desc)),
                group_id: Set(gid(&t(group))),
                categories: Set(if cats.is_empty() { String::new() } else { t(cats) }),
                skin: Set("list".to_string()),
                list_level: Set(1),
                read_level: Set(1),
                write_level: Set(write_level),
                comment_level: Set(2),
                download_level: Set(2),
                point_write: Set(10),
                point_comment: Set(5),
                point_download: Set(0),
                manager_id: Set(None),
                ..Default::default()
            }
            .insert(db)
            .await?;
            if let Some(id) = crate::handlers::localize::board_id_by_slug(db, slug).await? {
                crate::handlers::localize::seed_board_langs(pool, id, name, desc, cats).await?;
            }
        }
    }
    Ok(())
}

/// 메뉴 IA (D-236) — 비어 있을 때만. 기존 설치를 위한 위키(D-045)·서재(D-108) 1회 보강 포함.
async fn seed_menus(db: &DatabaseConnection, default_lang: &str) -> anyhow::Result<()> {
    let pool = db.get_postgres_connection_pool();
    let t = |k: &str| crate::i18n::translate(default_lang, k);
    // 메뉴 IA (D-236) — 평면 5개에서 묶음 구조로. 세 가지를 한꺼번에 고친다:
    //   1. 한국어 하드코딩 → 위 `t()` 로 설치 언어에 맞춰 넣는다
    //   2. feature 를 모르는 링크 → 꺼진 기능의 메뉴는 아예 만들지 않는다(D-163 스키마 매니페스트와 같은 원칙)
    //   3. 평면 → `parent_id` 2뎁스(D-050). 게시판이 늘어도 헤더가 터지지 않는다
    //
    // "홈"은 넣지 않는다 — 로고가 이미 `/` 다. 메뉴 한 칸을 로고와 같은 일에 쓰지 않는다.
    // 1뎁스는 링크가 아니라 묶음이지만 `url` 은 대표 자식과 같게 둔다 — 모바일에서 부모를
    // 눌러도 어딘가로 가야 하기 때문이다.
    //
    // 코어는 **자기가 시드한 게시판(notice/free/qna)** 과 코어 기능 화면만 가리킨다.
    // 갤러리·토론·매거진·블로그처럼 사이트가 만드는 게시판의 메뉴는 그 사이트가 더한다
    // (docs/main-renewal/03-navigation.md §5) — 없는 게시판을 가리키면 그것도 죽은 링크다.
    if menus::Entity::find().count(db).await? == 0 {
        // (부모키 또는 None, 제목키, url, 정렬)
        type Item = (Option<&'static str>, &'static str, &'static str, i64);
        let mut items: Vec<Item> = vec![
            (None, "seed.menu.community", "/board/free", 10),
            (Some("seed.menu.community"), "seed.menu.free", "/board/free", 11),
            (Some("seed.menu.community"), "seed.menu.qna", "/board/qna", 12),
        ];
        #[cfg(feature = "studio")]
        items.push((None, "seed.menu.books", "/books", 20));
        #[cfg(feature = "shop")]
        items.extend([
            (None, "seed.menu.store", "/shop", 30),
            (Some("seed.menu.store"), "seed.menu.shop_all", "/shop", 31),
            (Some("seed.menu.store"), "seed.menu.shop_orders", "/shop/orders", 32),
        ]);
        #[cfg(feature = "reserve")]
        items.extend([
            (None, "seed.menu.reserve", "/reserve", 40),
            (Some("seed.menu.reserve"), "seed.menu.rsv_events", "/reserve", 41),
            (Some("seed.menu.reserve"), "seed.menu.rsv_mine", "/reserve/my", 42),
        ]);
        items.push((None, "seed.menu.knowledge", "/faq", 50));
        #[cfg(feature = "wiki")]
        items.push((Some("seed.menu.knowledge"), "seed.menu.wiki", "/wiki", 51));
        items.extend([
            (Some("seed.menu.knowledge"), "seed.menu.faq", "/faq", 52),
            (Some("seed.menu.knowledge"), "seed.menu.inquiry", "/inquiry", 53),
            (None, "seed.menu.notice", "/board/notice", 60),
        ]);

        let mut parents: std::collections::HashMap<&str, i64> = std::collections::HashMap::new();
        for (parent, title_key, url, order) in items {
            let id = menus::ActiveModel {
                title: Set(t(title_key)),
                url: Set(url.to_string()),
                parent_id: Set(parent.and_then(|p| parents.get(p).copied())),
                sort_order: Set(order),
                ..Default::default()
            }
            .insert(db)
            .await?
            .id;
            crate::handlers::localize::seed_menu_langs(pool, id, title_key).await?;
            if parent.is_none() {
                parents.insert(title_key, id);
            }
        }
        // 아래 두 "1회 보강"(D-045/D-108)은 **기존 설치**를 위한 것이다. 갓 만든 DB 는
        // 위에서 이미 심었으므로 플래그를 함께 세워 중복 추가를 막는다.
        for key in ["seeded_wiki_menu", "seeded_books_menu"] {
            site_settings::ActiveModel { key: Set(key.to_string()), value: Set("1".to_string()) }
                .insert(db)
                .await?;
        }
    }

    // 위키 메뉴 1회 보강 (D-045): 위키(D-038)는 초기 메뉴 시드 이후 추가돼 진입점이 없었다.
    // 기존 설치/파생 사이트에도 한 번만 추가하고 플래그를 남겨, 관리자가 이후 삭제해도 되살리지 않는다.
    // 위키 메뉴는 그 기능이 켜져 있을 때만 심는다 (D-163) — 없는 화면으로 가는 메뉴는 링크가 아니라 404다.
    #[cfg(feature = "wiki")]
    if site_settings::Entity::find_by_id("seeded_wiki_menu".to_string()).one(db).await?.is_none() {
        menus::ActiveModel {
            title: Set(t("seed.menu.wiki")),
            url: Set("/wiki".to_string()),
            sort_order: Set(51),
            ..Default::default()
        }
        .insert(db)
        .await?;
        site_settings::ActiveModel {
            key: Set("seeded_wiki_menu".to_string()),
            value: Set("1".to_string()),
        }
        .insert(db)
        .await?;
    }

    // 서재 메뉴 1회 보강 (D-108): 책 리더(/books)는 리더 도입 이후 추가돼 진입점이 없었다.
    // 위키 메뉴 보강(D-045)과 동일 패턴 — 한 번만 추가하고 플래그를 남겨, 삭제해도 되살리지 않는다.
    // 서재 메뉴는 그 기능이 켜져 있을 때만 심는다 (D-163) — 없는 화면으로 가는 메뉴는 링크가 아니라 404다.
    #[cfg(feature = "studio")]
    if site_settings::Entity::find_by_id("seeded_books_menu".to_string()).one(db).await?.is_none() {
        menus::ActiveModel {
            title: Set(t("seed.menu.books")),
            url: Set("/books".to_string()),
            sort_order: Set(20),
            ..Default::default()
        }
        .insert(db)
        .await?;
        site_settings::ActiveModel {
            key: Set("seeded_books_menu".to_string()),
            value: Set("1".to_string()),
        }
        .insert(db)
        .await?;
    }
    Ok(())
}

/// 1st-party 앱 클라이언트 (§11-1) — `chat` 빌드에서만, 1회.
#[cfg(feature = "chat")]
async fn seed_app_client(db: &DatabaseConnection) -> anyhow::Result<()> {
    // 1st-party 앱 클라이언트 1회 시드 (§11-1) — **없으면 앱은 절대 로그인할 수 없다.**
    //
    // `api_clients.first_party` 는 기본값이 FALSE 다(서드파티가 비밀번호 문을 열지 못하게).
    // 그 결과 시드가 없으면 엔드포인트는 존재하지만 통과할 수 있는 클라이언트가 하나도 없다 —
    // 파생 사이트마다 손으로 SQL 을 넣게 만들면 뼈대가 아니다(D-026).
    //
    // 시크릿이 없는 `public` 클라이언트다: 앱 번들은 뜯어볼 수 있어 시크릿을 숨길 곳이 없고,
    // 그래서 신뢰는 시크릿이 아니라 `first_party` 플래그가 판정한다.
    // 한 번만 심고 플래그를 남긴다 — 관리자가 지우거나 비활성화하면 되살리지 않는다.
    if site_settings::Entity::find_by_id("seeded_app_client".to_string()).one(db).await?.is_none() {
        db.execute(Statement::from_sql_and_values(
            db.get_database_backend(),
            "INSERT INTO api_clients (client_id, secret_hash, name, description, client_type,
                                      scopes, write_mode, first_party, verified)
             VALUES ($1, '', $2, $3, 'public', $4, 'user', TRUE, TRUE)
             ON CONFLICT (client_id) DO NOTHING",
            [
                crate::APP_CLIENT_ID.into(),
                "Ondol Chat".into(),
                "First-party mobile app".into(),
                "message:read message:write".into(),
            ],
        ))
        .await?;
        site_settings::ActiveModel {
            key: Set("seeded_app_client".to_string()),
            value: Set("1".to_string()),
        }
        .insert(db)
        .await?;
    }
    Ok(())
}

/// 약관/개인정보 페이지 (D-022) — 비어 있을 때만, 사이트 기본 언어로 (D-155).
async fn seed_pages(db: &DatabaseConnection, default_lang: &str) -> anyhow::Result<()> {
    // 약관/개인정보 페이지 시드 (D-022): 가입 폼에서 링크된다.
    // 문구는 **사이트 기본 언어**로 시드한다 (D-155) — 예전에는 한국어 고정이라
    // `DEFAULT_LANG=en` 으로 띄운 파생 사이트도 가입 화면이 한국어 약관으로 갔다.
    // (이후 수정은 관리자 ▸ 페이지 관리. 시드는 최초 1회뿐이라 언어 변경을 따라가지 않는다.)
    if crate::entities::pages::Entity::find().count(db).await? == 0 {
        for slug in ["terms", "privacy"] {
            crate::entities::pages::ActiveModel {
                slug: Set(slug.to_string()),
                title: Set(crate::i18n::translate(default_lang, &format!("seed.{slug}.title"))),
                content: Set(crate::i18n::translate(default_lang, &format!("seed.{slug}.body"))),
                ..Default::default()
            }
            .insert(db)
            .await?;
        }
    }
    Ok(())
}

/// `site_settings` 기본값 — 키가 없을 때만. 기존 설치는 새 키만 채워져 업그레이드에 안전하다.
async fn seed_settings(db: &DatabaseConnection) -> anyhow::Result<()> {
    for (key, value) in [
        // 설치 마법사 (D-124): 기본 '0'(비발동) — 위 admin 랜덤 생성 분기가 '1'을 먼저 넣는다.
        // 기존 설치(키 없음)는 이 기본값으로 채워져 업그레이드 시 마법사가 뜨지 않는다.
        ("setup_pending", "0"),
        ("theme", "default"),
        ("site_name", "Ondol"),
        ("site_description", "함께 모여 이야기하는 따뜻한 공간"),
        // 빈 값이면 푸터가 i18n 문구("Ondol로 제작되었습니다" / "Powered by Ondol")로 폴백 (D-075)
        ("footer_text", ""),
        ("write_interval_sec", "30"),
        ("banned_words", ""),
        ("banned_ips", ""),
        ("admin_ips", ""),
        ("require_email_verification", "0"),
        ("dormant_days", "365"),
        ("withdraw_grace_days", "7"),
        // 새 기기 로그인 알림 (§12-2, D-172): 기본 켜짐 — 정보성 알림이라 SMTP 미설정이면
        // LogMailer 가 조용히 건너뛴다(D-026 자격증명 없이도 정상 동작).
        ("device_login_notify", "1"),
        // WAF (D-040): 보편적 스캐너 함정 경로는 기본 차단(실제 앱이 안 쓰는 경로),
        // UA 차단·레이트리밋은 기본 비활성(오탐 방지) — 관리자가 /admin/waf에서 조정
        ("waf_ua_block", ""),
        ("waf_honeypots", "/wp-login.php,/xmlrpc.php,/.env,/.git/config"),
        ("waf_rate_limit", "0"),
        // SEO (D-041): 검색엔진 사이트 인증 — 기본 빈값(관리자가 /admin/settings에서 입력)
        ("google_site_verification", ""),
        ("naver_site_verification", ""),
        // 위키 접근제어 (D-047): 작성(새 문서)은 우수회원(5), 편집(기존)은 회원(2), 승인 비활성
        ("wiki_create_level", "5"),
        ("wiki_edit_level", "2"),
        ("wiki_require_approval", "0"),
        // SNS 마케팅 발행 승인 게이트 (D-259, §4-4·§15-2): 기본 OFF — 1인 운영 사이트에서
        // 자기가 쓰고 자기가 승인하는 절차는 순수한 마찰이다(D-026).
        ("social_require_approval", "0"),
        // 채팅 공개 채널 생성 레벨 (§16-2, D-201 잔여): 기본 1 = 문턱 없음(지금까지의 동작 유지)
        ("chat_channel_min_level", "1"),
        // 채팅 메시지 보존 정책 (§11-6, D-205): 기본 0 = 무제한(뼈대는 아무것도 지우지 않는다).
        // 켜졌을 때 기본 방식은 anonymize(본문만 비움) — hard(행 삭제)보다 덜 파괴적이다.
        ("chat_retention_days", "0"),
        ("chat_retention_mode", "anonymize"),
        // GEO (D-110): AI 크롤러 차단 정책은 기본 공집합(전부 허용 — 뼈대 중립 D-026),
        // 강제 차단(WAF 연동) 비활성, llms.txt 제공 활성, 소개/추가 마크다운은 빈값
        ("geo_bot_blocked", "[]"),
        ("geo_bot_enforce", "0"),
        ("geo_llms_enabled", "1"),
        ("geo_llms_intro", ""),
        ("geo_llms_extra", ""),
        // GEO P2 (D-110): 조직 외부 프로필(sameAs) — 홈 Organization JSON-LD의 E-E-A-T 신호
        ("geo_org_sameas", "[]"),
    ] {
        if site_settings::Entity::find_by_id(key.to_string()).one(db).await?.is_none() {
            site_settings::ActiveModel {
                key: Set(key.to_string()),
                value: Set(value.to_string()),
            }
            .insert(db)
            .await?;
        }
    }
    Ok(())
}
