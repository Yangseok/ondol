//! 원고 내보내기 (D-328) — 책을 한 번 읽어 TXT·EPUB·DOCX 로 만든다.
//!
//! 읽기(async)와 만들기(순수)를 나눈다. 작가용 파일이라 빈 회차와 검토가 필요한 회차도 넣고, 첫 장 앞의 회차도
//! 버리지 않는다. 확정하지 않은 초안과 설정 자료는 넣지 않는다 — 원고만 낸다.

use sha2::Digest;

use crate::domain::text::normalize_newlines;

use super::NodeKind;

pub struct ExportBook {
    /// 책의 고유 번호(UUID) — 다시 내보내도 같아야 전자책 앱이 같은 책으로 안다.
    pub uid: String,
    pub title: String,
    /// 집필 언어 — ko | en | ja.
    pub lang: String,
    pub nodes: Vec<ExportNode>,
}

pub struct ExportNode {
    pub kind: NodeKind,
    pub title: String,
    pub content: String,
}

pub async fn load_export_book(pool: &sqlx::PgPool, project_id: i64) -> Result<ExportBook, sqlx::Error> {
    let (title, lang, created_at): (String, String, chrono::DateTime<chrono::Utc>) =
        sqlx::query_as("SELECT title, writing_lang, created_at FROM book_projects WHERE id=$1")
            .bind(project_id)
            .fetch_one(pool)
            .await?;
    let nodes: Vec<(String, String, String)> =
        sqlx::query_as("SELECT kind, title, content FROM book_nodes WHERE project_id=$1 ORDER BY order_index, id")
            .bind(project_id)
            .fetch_all(pool)
            .await?;
    // 만든 때를 섞어 다른 사이트의 같은 번호 책과 겹치지 않게 한다.
    let digest = sha2::Sha256::digest(format!("ondol-book:{project_id}:{}", created_at.timestamp_micros()));
    let mut id = [0u8; 16];
    id.copy_from_slice(&digest[..16]);
    Ok(ExportBook {
        uid: uuid::Builder::from_custom_bytes(id).into_uuid().to_string(),
        title,
        lang,
        nodes: nodes
            .into_iter()
            .map(|(kind, title, content)| ExportNode { kind: NodeKind::from_db(&kind), title, content })
            .collect(),
    })
}

/// XML 의 글과 속성값에 넣을 글 — 특수 글자를 바꾸고 XML 1.0 이 받지 않는 글자를 뺀다.
pub(super) fn xml_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '\u{0}'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => {}
            c => out.push(c),
        }
    }
    out
}

/// 이스케이프한 제목. 보이는 글이 없으면 줄표 — 목차의 빈 고리는 EPUB 형식 오류다.
pub(super) fn heading(title: &str) -> String {
    let title = xml_text(title);
    match title.trim() {
        "" => "—".to_string(),
        t => t.to_string(),
    }
}

/// 본문 → 문단 → 줄. 빈 줄이 문단을 나눈다. 문단 첫머리의 들여쓰기는 남긴다.
pub(super) fn paragraphs(content: &str) -> Vec<Vec<String>> {
    normalize_newlines(content)
        .split("\n\n")
        .map(|p| p.trim_matches('\n'))
        .filter(|p| !p.trim().is_empty())
        .map(|p| p.split('\n').map(str::to_string).collect())
        .collect()
}

/// 글만 있는 파일 (UTF-8, LF). 회차 제목 앞에는 빈 줄 둘, 권·장 제목 앞에는 셋을 둔다 — 다시 가져올 때 번호 없는
/// 장 제목을 이 자리로 알아본다([`crate::domain::manuscript`]).
pub fn render_txt(b: &ExportBook) -> String {
    let mut out = format!("{}\n", b.title.trim());
    for n in &b.nodes {
        let title = n.title.trim();
        if !title.is_empty() {
            let gap = if n.kind == NodeKind::Section { "\n\n" } else { "\n\n\n" };
            out.push_str(&format!("{gap}{title}\n"));
        }
        let content = normalize_newlines(&n.content);
        if !content.trim().is_empty() {
            out.push_str(&format!("\n{}\n", content.trim_end().trim_start_matches('\n')));
        }
    }
    out
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::domain::manuscript::{split_manuscript, SplitRule};

    pub(crate) fn node(kind: NodeKind, title: &str, content: &str) -> ExportNode {
        ExportNode { kind, title: title.into(), content: content.into() }
    }

    /// 형식이 깨지기 쉬운 것을 모은 책 — 첫 장 앞의 회차, 권, 빈 장·회차, 빈 제목, 특수 글자, 제어 문자.
    pub(crate) fn tricky_book() -> ExportBook {
        use NodeKind::*;
        ExportBook {
            uid: "9a6b2f0e-3a51-4c1f-8c55-0f6f9f5d0c11".into(),
            title: "역 & <창고> \"이야기\"\u{1}".into(),
            lang: "ko".into(),
            nodes: vec![
                node(Section, "머리말", "첫 장보다 앞에 있는 글"),
                node(Part, "1권", ""),
                node(Chapter, "첫 장 <1>", ""),
                node(Section, "제1화 막차 & 비", "비가 왔다.\r\n둘째 줄\r\n\r\n  들여 쓴 문단 <b>\"그대로\"</b> ]]> &amp;\n\n\n셋째\u{0}\u{b}\u{1f}\u{fffe}\u{ffff}끝😀"),
                node(Section, "", "제목 없는 회차"),
                node(Section, "빈 회차", ""),
                node(Chapter, "", ""),
                node(Chapter, "빈 장", ""),
            ],
        }
    }

    pub(crate) fn unzip(bytes: &[u8]) -> Vec<(String, String)> {
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("zip 이 아니다");
        (0..z.len())
            .map(|i| {
                let mut f = z.by_index(i).unwrap();
                let mut s = String::new();
                std::io::Read::read_to_string(&mut f, &mut s).unwrap();
                (f.name().unwrap().into_owned(), s)
            })
            .collect()
    }

    /// XML 을 끝까지 읽어 (요소 이름 → 속성 문자열) 목록과 이어 붙인 글을 돌려준다.
    pub(crate) fn parse_xml(name: &str, xml: &str) -> (Vec<(String, String)>, String) {
        use quick_xml::events::Event;
        let mut r = quick_xml::Reader::from_str(xml);
        r.config_mut().check_end_names = true;
        let (mut els, mut text, mut depth) = (vec![], String::new(), 0i32);
        loop {
            match r.read_event().unwrap_or_else(|e| panic!("{name}: XML 이 깨졌다: {e}")) {
                Event::Start(e) => {
                    depth += 1;
                    els.push((String::from_utf8_lossy(e.name().0).into_owned(), attrs(name, &e)));
                }
                Event::Empty(e) => els.push((String::from_utf8_lossy(e.name().0).into_owned(), attrs(name, &e))),
                Event::End(_) => depth -= 1,
                Event::Text(t) => text.push_str(&t.decode().unwrap_or_else(|e| panic!("{name}: {e}"))),
                // 글 속의 `&amp;`·`&#39;` 는 글과 따로 온다. 모르는 이름이면 깨진 XML 이다.
                Event::GeneralRef(e) => match e.resolve_char_ref().unwrap_or_else(|e| panic!("{name}: {e}")) {
                    Some(c) => text.push(c),
                    None => {
                        let ent = e.decode().unwrap();
                        text.push_str(
                            quick_xml::escape::resolve_predefined_entity(&ent)
                                .unwrap_or_else(|| panic!("{name}: 모르는 개체 &{ent};")),
                        );
                    }
                },
                Event::Eof => break,
                _ => {}
            }
        }
        assert_eq!(depth, 0, "{name}: 닫지 않은 요소");
        (els, text)
    }

    fn attrs(name: &str, e: &quick_xml::events::BytesStart) -> String {
        e.attributes()
            .map(|a| {
                let a = a.unwrap_or_else(|e| panic!("{name}: {e}"));
                format!("{}={} ", String::from_utf8_lossy(a.key.0), a.normalized_value(quick_xml::XmlVersion::Explicit1_0).unwrap())
            })
            .collect()
    }

    #[test]
    fn control_characters_are_removed_from_xml() {
        assert_eq!(xml_text("a\u{0}b\u{8}c\u{b}\u{c}\u{e}\u{1f}d\u{fffe}\u{ffff}e"), "abcde");
        assert_eq!(xml_text("줄\n탭\t\u{85}\u{e000}😀"), "줄\n탭\t\u{85}\u{e000}😀", "XML 이 받는 글자는 남긴다");
        assert_eq!(xml_text("<a href=\"x\">'&amp;'</a>"), "&lt;a href=&quot;x&quot;&gt;&#39;&amp;amp;&#39;&lt;/a&gt;");
    }

    #[test]
    fn sections_before_first_chapter_are_exported() {
        let b = tricky_book();
        let txt = render_txt(&b);
        let epub = super::super::render_epub(&b, chrono::DateTime::UNIX_EPOCH).unwrap();
        let docx = super::super::render_docx(&b).unwrap();
        for (what, all) in [
            ("txt", txt),
            ("epub", unzip(&epub).into_iter().map(|f| f.1).collect::<String>()),
            ("docx", unzip(&docx).into_iter().map(|f| f.1).collect::<String>()),
        ] {
            for s in ["머리말", "첫 장보다 앞에 있는 글", "1권", "빈 회차", "제목 없는 회차", "빈 장", "셋째"] {
                assert!(all.contains(s), "{what}: `{s}` 가 빠졌다");
            }
            assert!(all.find("머리말") < all.find("첫 장보다 앞에 있는 글"));
        }
    }

    /// 내보낸 TXT 를 다시 나누면 같은 회차가 나온다.
    #[test]
    fn txt_round_trip_gives_the_same_sections() {
        let parts = [("제1화 막차", "비가 왔다.\n\n  들여 쓴 줄\n\n\n끝."), ("제2화", "“말” & <글>"), ("제3화 빈 글", "")];
        let mut nodes = vec![node(NodeKind::Chapter, "첫 장", "")];
        nodes.extend(parts.iter().map(|(t, c)| node(NodeKind::Section, t, c)));
        let b = ExportBook { uid: String::new(), title: "책".into(), lang: "ko".into(), nodes };
        let txt = render_txt(&b);
        assert!(txt.ends_with('\n') && !txt.contains('\r'));
        let back = split_manuscript(&txt, SplitRule::Auto);
        assert_eq!((back.left_out, back.chapters.len(), back.chapters[0].title.as_str()), (vec!["책".to_string()], 1, "첫 장"));
        let got: Vec<_> = back.chapters[0].sections.iter().map(|s| (s.title.as_str(), s.body.as_str())).collect();
        assert_eq!(got, parts);
    }
}
