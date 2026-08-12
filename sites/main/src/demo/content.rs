//! 데모 콘텐츠 파일의 스키마와 임베드 (D-238).
//!
//! `content/*.toml` 을 `include_str!` 로 **바이너리에 임베드**한다 — 배포에 데이터 파일이
//! 따라다니지 않는다(코어가 `migrations/`·`i18n/` 에 쓰는 것과 같은 방식).
//! 사진도 같은 이유로 `include_dir!` 로 함께 실린다.
//!
//! 파일 형식과 규칙은 `sites/main/content/README.md` 참고.

use ondol_core::serde::Deserialize;

/// 콘텐츠 파일이 참조하는 사진 원본. 테마 자산(`themes/<id>/assets/photos`)을 런타임에
/// 읽지 않는다 — 테마는 교체 가능한 패키지라 사라질 수 있다.
pub static PHOTOS: include_dir::Dir<'_> =
    include_dir::include_dir!("$CARGO_MANIFEST_DIR/content/photos");

pub const USERS: &str = include_str!("../../content/users.toml");
pub const SHOP: &str = include_str!("../../content/shop.toml");
pub const RESERVE: &str = include_str!("../../content/reserve.toml");
pub const WIKI: &str = include_str!("../../content/wiki.toml");
pub const BOOKS: &str = include_str!("../../content/books.toml");
pub const BANNERS: &str = include_str!("../../content/banners.toml");

/// (게시판 slug, 스킨, 이름 키, 설명 키, 카테고리 키, TOML)
///
/// 앞의 셋(notice/free/qna)은 **코어가 시드한다** — 파생이 상속하는 최소 골격이다.
/// 여기 넷은 `sites/main` 이 만든다. 메뉴도 같은 선에서 갈린다(03-navigation.md §5).
pub const BOARDS: &[(&str, &str, &str, &str, &str, &str)] = &[
    (
        "gallery",
        "gallery",
        "seed.board.gallery_name",
        "seed.board.gallery_desc",
        "seed.board.gallery_cats",
        include_str!("../../content/posts/gallery.toml"),
    ),
    (
        "forum",
        "list",
        "seed.board.forum_name",
        "seed.board.forum_desc",
        "seed.board.forum_cats",
        include_str!("../../content/posts/forum.toml"),
    ),
    (
        "magazine",
        "magazine",
        "seed.board.magazine_name",
        "seed.board.magazine_desc",
        "seed.board.magazine_cats",
        include_str!("../../content/posts/magazine.toml"),
    ),
    (
        "blog",
        "blog",
        "seed.board.blog_name",
        "seed.board.blog_desc",
        "seed.board.blog_cats",
        include_str!("../../content/posts/blog.toml"),
    ),
];

/// 코어가 이미 만들어 둔 게시판에 글만 채운다.
pub const CORE_BOARD_POSTS: &[(&str, &str)] = &[
    ("free", include_str!("../../content/posts/free.toml")),
    ("qna", include_str!("../../content/posts/qna.toml")),
];

// ─────────────────────────── 스키마 ───────────────────────────
// serde 는 모르는 필드를 무시한다. `bio` 처럼 코어 스키마에 대응 컬럼이 없는 항목은
// 데이터를 쓰는 사람이 인물의 목소리를 일관되게 유지하도록 파일에만 남겨 둔다.

#[derive(Deserialize)]
#[serde(crate = "ondol_core::serde")]
pub struct UserFile {
    pub user: Vec<User>,
}

#[derive(Deserialize)]
#[serde(crate = "ondol_core::serde")]
pub struct User {
    pub username: String,
    pub nickname: String,
    pub email: String,
    pub level: i64,
    pub point: i64,
    pub joined_days_ago: i64,
}

#[derive(Deserialize)]
#[serde(crate = "ondol_core::serde")]
pub struct PostFile {
    pub post: Vec<Post>,
}

#[derive(Deserialize)]
#[serde(crate = "ondol_core::serde")]
pub struct Post {
    /// `users.toml` 의 nickname. 없으면 손님 글이 된다.
    pub author: Option<String>,
    pub title: String,
    #[serde(default)]
    pub category: String,
    pub body: String,
    pub days_ago: i64,
    #[serde(default)]
    pub likes: i64,
    #[serde(default)]
    pub views: i64,
    #[serde(default)]
    pub summary: String,
    /// `content/photos/` 안의 파일명 → `posts.cover_image`
    pub cover: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// `content/photos/` 안의 파일명 → `attachments`
    #[serde(default)]
    pub attachments: Vec<String>,
    #[serde(default)]
    pub notice: bool,
    #[serde(default)]
    pub comment: Vec<Comment>,
}

#[derive(Deserialize)]
#[serde(crate = "ondol_core::serde")]
pub struct Comment {
    pub author: Option<String>,
    pub body: String,
    pub days_ago: i64,
    /// 같은 글 안 댓글의 1-기반 순번 → 그 댓글의 대댓글이 된다.
    pub parent: Option<usize>,
}

#[derive(Deserialize)]
#[serde(crate = "ondol_core::serde")]
pub struct ShopFile {
    pub product: Vec<Product>,
}

#[derive(Deserialize)]
#[serde(crate = "ondol_core::serde")]
pub struct Product {
    pub name: String,
    #[serde(default)]
    pub category: String,
    pub price: i64,
    /// 할인가. 코어 스키마에는 원가 컬럼이 없으므로 **이 값이 판매가**가 된다.
    pub sale_price: Option<i64>,
    #[serde(default)]
    pub stock: i64,
    #[serde(default)]
    pub image: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub review: Vec<Review>,
}

#[derive(Deserialize)]
#[serde(crate = "ondol_core::serde")]
pub struct Review {
    pub author: String,
    pub rating: i64,
    pub body: String,
    pub days_ago: i64,
}

#[derive(Deserialize)]
#[serde(crate = "ondol_core::serde")]
pub struct ReserveFile {
    pub event: Vec<Event>,
}

#[derive(Deserialize)]
#[serde(crate = "ondol_core::serde")]
pub struct Event {
    pub title: String,
    #[serde(default)]
    pub venue: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub body: String,
    pub slot: Vec<Slot>,
}

#[derive(Deserialize)]
#[serde(crate = "ondol_core::serde")]
pub struct Slot {
    pub days_ahead: i64,
    pub time: String,
    pub open_days_ago: i64,
    /// 지정석형: 등급별 가격·좌석 수. 있으면 `capacity` 는 NULL 이다.
    #[serde(default)]
    pub grades: Vec<Grade>,
    pub capacity: Option<i64>,
    /// 정원형 잔여 — `capacity - remaining` 만큼 확정 예매를 만들어 재현한다.
    pub remaining: Option<i64>,
    #[serde(default)]
    pub price: i64,
}

#[derive(Deserialize)]
#[serde(crate = "ondol_core::serde")]
pub struct Grade {
    pub name: String,
    pub price: i64,
    pub seats: i64,
}

#[derive(Deserialize)]
#[serde(crate = "ondol_core::serde")]
pub struct WikiFile {
    pub page: Vec<WikiPage>,
}

#[derive(Deserialize)]
#[serde(crate = "ondol_core::serde")]
pub struct WikiPage {
    pub title: String,
    pub editor: String,
    /// 마지막 개정 시각. 둘 중 하나만 쓴다.
    pub hours_ago: Option<i64>,
    pub days_ago: Option<i64>,
    #[serde(default)]
    pub edit_comment: String,
    /// 마지막 개정의 증감 글자 수 — 홈이 `+412` 처럼 보여 준다.
    /// 직전 판을 이 길이만큼 짧게 만들어 재현한다.
    #[serde(default)]
    pub added_chars: i64,
    pub body: String,
}

#[derive(Deserialize)]
#[serde(crate = "ondol_core::serde")]
pub struct BookFile {
    pub book: Vec<Book>,
}

#[derive(Deserialize)]
#[serde(crate = "ondol_core::serde")]
pub struct Book {
    pub title: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub genre: String,
    pub author: String,
    #[serde(default)]
    pub cover: String,
    #[serde(default)]
    pub status: String,
    /// 여기까지만 공개(연재중). 없으면 전부 공개 = 완결.
    pub published_upto: Option<i64>,
    #[serde(default)]
    pub logline: String,
    #[serde(default)]
    pub synopsis: String,
    #[serde(default)]
    pub chapters: Vec<String>,
    #[serde(default)]
    pub opening: String,
}

#[derive(Deserialize)]
#[serde(crate = "ondol_core::serde")]
pub struct BannerFile {
    pub banner: Vec<Banner>,
}

#[derive(Deserialize)]
#[serde(crate = "ondol_core::serde")]
pub struct Banner {
    pub title: String,
    pub image: String,
    #[serde(default)]
    pub link: String,
    #[serde(default)]
    pub sort_order: i64,
}
