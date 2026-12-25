//! EPUB 3 만들기 (D-328). 파일 하나가 장 하나다.

use std::io::Write;

use chrono::{DateTime, Utc};
use zip::write::SimpleFileOptions;
use zip::CompressionMethod;

use super::export::{heading, paragraphs, xml_text, ExportBook};
use super::NodeKind;

/// 파일 하나에 담는 본문 글자 수 — 넘으면 다음 회차부터 새 파일이다. 회차는 자르지 않는다.
const MAX_FILE_CHARS: usize = 100_000;

const CONTAINER: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>
"#;
const STYLE: &str = "body{line-height:1.8}h1{font-size:1.5em;margin:2em 0 1.5em}h2{font-size:1.2em;margin:2em 0 1.2em}\
p{margin:0 0 1em}.cover{margin-top:30%;text-align:center}\n";

/// 본문 파일 하나.
struct Page {
    name: String,
    html: String,
    chars: usize,
}

pub fn render_epub(b: &ExportBook, modified: DateTime<Utc>) -> anyhow::Result<Vec<u8>> {
    let title = heading(&b.title);
    let mut pages = vec![Page { name: "title.xhtml".into(), html: format!("<h1 class=\"cover\">{title}</h1>\n"), chars: 0 }];
    // 목차: (주소, 제목, 딸린 회차). 첫 장 앞의 회차는 맨 바깥에 놓인다.
    type Link = (String, String); // 주소, 제목
    let mut toc: Vec<(String, String, Vec<Link>)> = vec![("title.xhtml".into(), title.clone(), vec![])];
    let mut in_chapter = false;
    for (i, n) in b.nodes.iter().enumerate() {
        let name = heading(&n.title);
        let id = format!("n{}", i + 1);
        let chars = n.content.chars().count();
        let section = n.kind == NodeKind::Section;
        let last = &pages[pages.len() - 1];
        if !section || pages.len() == 1 || (last.chars > 0 && last.chars + chars > MAX_FILE_CHARS) {
            pages.push(Page { name: format!("c{:04}.xhtml", pages.len()), html: String::new(), chars: 0 });
        }
        let at = pages.len() - 1;
        let page = &mut pages[at];
        let href = format!("{}#{id}", page.name);
        if section {
            page.chars += chars;
            page.html.push_str(&format!("<section id=\"{id}\"><h2>{name}</h2>\n"));
            for lines in paragraphs(&n.content) {
                let lines: Vec<String> = lines.iter().map(|l| xml_text(l)).collect();
                page.html.push_str(&format!("<p>{}</p>\n", lines.join("<br/>")));
            }
            page.html.push_str("</section>\n");
            match toc.last_mut() {
                Some(parent) if in_chapter => parent.2.push((href, name)),
                _ => toc.push((href, name, vec![])),
            }
        } else {
            in_chapter = true;
            page.html.push_str(&format!("<h1 id=\"{id}\">{name}</h1>\n"));
            toc.push((href, name, vec![]));
        }
    }

    let link = |(href, name): (&str, &str)| format!("<a href=\"{href}\">{name}</a>");
    let mut nav = format!("<nav epub:type=\"toc\" id=\"toc\"><h1>{title}</h1><ol>\n");
    for (href, name, sections) in &toc {
        nav.push_str(&format!("<li>{}", link((href, name))));
        if !sections.is_empty() {
            let items: String = sections.iter().map(|(h, n)| format!("<li>{}</li>\n", link((h, n)))).collect();
            nav.push_str(&format!("<ol>\n{items}</ol>"));
        }
        nav.push_str("</li>\n");
    }
    nav.push_str("</ol></nav>\n");

    let lang = xml_text(&b.lang);
    let xhtml = |body: &str| {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n\
             <html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" lang=\"{lang}\" xml:lang=\"{lang}\">\
             <head><meta charset=\"UTF-8\"/><title>{title}</title><link rel=\"stylesheet\" type=\"text/css\" href=\"style.css\"/></head>\n\
             <body>\n{body}</body></html>\n"
        )
    };
    let items: String = pages
        .iter()
        .enumerate()
        .map(|(i, p)| format!("<item id=\"p{i}\" href=\"{}\" media-type=\"application/xhtml+xml\"/>\n", p.name))
        .collect();
    let spine: String = (0..pages.len()).map(|i| format!("<itemref idref=\"p{i}\"/>")).collect();
    let opf = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"uid\" xml:lang=\"{lang}\">\n\
         <metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:identifier id=\"uid\">urn:uuid:{}</dc:identifier>\
         <dc:title>{title}</dc:title><dc:language>{lang}</dc:language>\
         <meta property=\"dcterms:modified\">{}</meta></metadata>\n\
         <manifest>\n<item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>\n\
         <item id=\"css\" href=\"style.css\" media-type=\"text/css\"/>\n{items}</manifest>\n<spine>{spine}</spine>\n</package>\n",
        xml_text(&b.uid),
        modified.format("%Y-%m-%dT%H:%M:%SZ"),
    );

    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    // 첫 항목은 압축하지 않는다 — 파일 첫머리의 정해진 자리에서 형식을 알아본다.
    z.start_file("mimetype", SimpleFileOptions::default().compression_method(CompressionMethod::Stored))?;
    z.write_all(b"application/epub+zip")?;
    let mut add = |name: &str, body: &str| -> anyhow::Result<()> {
        z.start_file(name, SimpleFileOptions::default().compression_method(CompressionMethod::Deflated))?;
        Ok(z.write_all(body.as_bytes())?)
    };
    add("META-INF/container.xml", CONTAINER)?;
    add("OEBPS/content.opf", &opf)?;
    add("OEBPS/nav.xhtml", &xhtml(&nav))?;
    add("OEBPS/style.css", STYLE)?;
    for p in &pages {
        add(&format!("OEBPS/{}", p.name), &xhtml(&p.html))?;
    }
    Ok(z.finish()?.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::book::export::tests::{node, parse_xml, tricky_book, unzip};
    use crate::book::NodeKind::*;

    fn now() -> DateTime<Utc> {
        DateTime::from_timestamp(1_780_000_000, 0).unwrap()
    }

    /// 형식 검사기를 돌린다 — 오류는 물론 경고도 없어야 한다. 검사기가 없으면 건너뛰지 않고 실패한다.
    fn epubcheck(what: &str, bytes: &[u8]) {
        let path = std::env::temp_dir().join(format!("ondol-epub-{}.epub", uuid::Uuid::new_v4()));
        std::fs::write(&path, bytes).unwrap();
        let out = std::process::Command::new("epubcheck").arg("--failonwarnings").arg(&path).output();
        std::fs::remove_file(&path).unwrap();
        let out = out.unwrap_or_else(|e| {
            panic!("epubcheck 를 실행하지 못했다({e}). EPUB 형식은 이 도구로만 확인한다 — 설치: brew install epubcheck | apt-get install epubcheck")
        });
        let log = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(out.status.success() && !log.contains("ERROR(") && !log.contains("WARNING("), "{what}: epubcheck\n{log}");
    }

    #[test]
    fn epub_first_entry_is_uncompressed_mimetype() {
        let bytes = render_epub(&tricky_book(), now()).unwrap();
        // 파일 첫머리의 정해진 자리에 그대로 보여야 한다 — 이것으로 형식을 알아보는 프로그램이 있다.
        assert_eq!(bytes.get(..4), Some(&b"PK\x03\x04"[..]));
        assert_eq!(&bytes[8..10], &[0, 0], "무압축");
        assert_eq!(&bytes[28..30], &[0, 0], "덧붙은 칸이 없다");
        assert_eq!(&bytes[30..58], b"mimetypeapplication/epub+zip");
    }

    #[test]
    fn epub_manifest_matches_files() {
        let files = unzip(&render_epub(&tricky_book(), now()).unwrap());
        for (name, xml) in files.iter().filter(|(n, _)| n != "mimetype" && !n.ends_with(".css")) {
            parse_xml(name, xml);
        }
        let get = |n: &str| &files.iter().find(|f| f.0 == n).unwrap_or_else(|| panic!("{n} 이 없다")).1;
        assert!(get("META-INF/container.xml").contains("full-path=\"OEBPS/content.opf\""));
        let (els, text) = parse_xml("opf", get("OEBPS/content.opf"));
        let mut listed: Vec<String> = els.iter().filter(|e| e.0 == "item")
            .map(|e| format!("OEBPS/{}", e.1.split(' ').find_map(|a| a.strip_prefix("href=")).unwrap())).collect();
        let mut actual: Vec<String> = files.iter().map(|f| f.0.clone()).filter(|n| n.starts_with("OEBPS/") && !n.ends_with(".opf")).collect();
        listed.sort();
        actual.sort();
        assert_eq!(listed, actual);
        assert_eq!(els.iter().filter(|e| e.0 == "itemref").count(), actual.iter().filter(|n| n.ends_with(".xhtml") && !n.ends_with("nav.xhtml")).count());
        for s in ["역 & <창고> \"이야기\"", "urn:uuid:9a6b2f0e-3a51-4c1f-8c55-0f6f9f5d0c11", "2026-05-28T20:26:40Z", "ko"] {
            assert!(text.contains(s), "{s}: {text}");
        }
        // 목차의 고리는 모두 있는 파일의 있는 자리를 가리킨다.
        let (nav, _) = parse_xml("nav", get("OEBPS/nav.xhtml"));
        let links: Vec<&str> = nav.iter().filter(|e| e.0 == "a").map(|e| e.1.trim().strip_prefix("href=").unwrap()).collect();
        assert_eq!(links.len(), 1 + tricky_book().nodes.len(), "표지와 모든 권·장·회차");
        for link in links {
            let (file, id) = link.split_once('#').unwrap_or((link, ""));
            let body = get(&format!("OEBPS/{file}"));
            assert!(id.is_empty() || body.contains(&format!("id=\"{id}\"")), "{link}");
        }
    }

    #[test]
    fn epub_passes_epubcheck() {
        let empty = |title: &str, lang: &str| ExportBook { uid: tricky_book().uid, title: title.into(), lang: lang.into(), nodes: vec![] };
        epubcheck("까다로운 책", &render_epub(&tricky_book(), now()).unwrap());
        epubcheck("빈 책", &render_epub(&empty("책", "ja"), now()).unwrap());
        epubcheck("제목이 빈 책", &render_epub(&empty(" \u{1}", "en"), now()).unwrap());
        let mut only = empty("장 없는 책", "ko");
        only.nodes = vec![node(Section, "1", "가"), node(Section, "2", "나")];
        epubcheck("장 없는 책", &render_epub(&only, now()).unwrap());
    }

    /// 한 장이 아주 길면 파일을 나눈다 — 전자책 앱은 큰 파일 하나를 열지 못하거나 느려진다. 회차는 자르지 않는다.
    #[test]
    fn long_chapters_are_split_into_files() {
        let mut b = tricky_book();
        b.nodes = vec![node(Chapter, "긴 장", "")];
        b.nodes.extend((1..=30).map(|i| node(Section, &format!("제{i}화"), &"가나다라마 바사\n\n".repeat(1_000))));
        let bytes = render_epub(&b, now()).unwrap();
        let files = unzip(&bytes);
        let chapters: Vec<_> = files.iter().filter(|f| f.1.contains("<section")).collect();
        assert!(chapters.len() > 2, "{}", chapters.len());
        assert!(chapters.iter().all(|f| f.1.chars().count() < 200_000));
        assert_eq!(files.iter().map(|f| f.1.matches("가나다라마 바사").count()).sum::<usize>(), 30_000);
        epubcheck("긴 장", &bytes);
    }
}
