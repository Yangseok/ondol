//! 워드 문서(DOCX) 만들기 (D-328) — 제목과 문단만 있는 가장 작은 문서.

use std::io::Write;

use zip::write::SimpleFileOptions;
use zip::CompressionMethod;

use super::export::{heading, paragraphs, xml_text, ExportBook};
use super::NodeKind;

const CONTENT_TYPES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/></Types>
"#;
const RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>
"#;
const DOCUMENT_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>
"#;
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

pub fn render_docx(b: &ExportBook) -> anyhow::Result<Vec<u8>> {
    let styled = |style: &str, title: &str| {
        format!("<w:p><w:pPr><w:pStyle w:val=\"{style}\"/></w:pPr>{}</w:p>\n", run(&heading(title)))
    };
    let mut body = styled("Title", &b.title);
    for n in &b.nodes {
        if n.kind == NodeKind::Section {
            body.push_str(&styled("Heading2", &n.title));
            for lines in paragraphs(&n.content) {
                let lines: Vec<String> = lines.iter().map(|l| run(&xml_text(l))).collect();
                body.push_str(&format!("<w:p>{}</w:p>\n", lines.join("<w:r><w:br/></w:r>")));
            }
        } else {
            body.push_str(&styled("Heading1", &n.title));
        }
    }
    // A4, 여백 2.5cm.
    let document = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:document xmlns:w=\"{W}\"><w:body>\n{body}\
         <w:sectPr><w:pgSz w:w=\"11906\" w:h=\"16838\"/>\
         <w:pgMar w:top=\"1418\" w:right=\"1418\" w:bottom=\"1418\" w:left=\"1418\" w:header=\"709\" w:footer=\"709\" w:gutter=\"0\"/></w:sectPr>\
         </w:body></w:document>\n"
    );

    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, xml) in [
        ("[Content_Types].xml", CONTENT_TYPES),
        ("_rels/.rels", RELS),
        ("word/document.xml", &document),
        ("word/_rels/document.xml.rels", DOCUMENT_RELS),
        ("word/styles.xml", &styles(&b.lang)),
    ] {
        z.start_file(name, SimpleFileOptions::default().compression_method(CompressionMethod::Deflated))?;
        z.write_all(xml.as_bytes())?;
    }
    Ok(z.finish()?.into_inner())
}

/// 이스케이프한 글 한 줄.
fn run(text: &str) -> String {
    format!("<w:r><w:t xml:space=\"preserve\">{text}</w:t></w:r>")
}

fn styles(lang: &str) -> String {
    let (east, font) = if lang == "ja" { ("ja-JP", "Yu Gothic") } else { ("ko-KR", "Malgun Gothic") };
    let head = |id: &str, name: &str, ppr: &str, size: u32| {
        format!(
            "<w:style w:type=\"paragraph\" w:styleId=\"{id}\"><w:name w:val=\"{name}\"/><w:basedOn w:val=\"Normal\"/>\
             <w:next w:val=\"Normal\"/><w:qFormat/><w:pPr>{ppr}</w:pPr><w:rPr><w:b/><w:sz w:val=\"{size}\"/></w:rPr></w:style>\n"
        )
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:styles xmlns:w=\"{W}\">\
         <w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii=\"{font}\" w:hAnsi=\"{font}\" w:eastAsia=\"{font}\"/>\
         <w:sz w:val=\"22\"/><w:lang w:val=\"en-US\" w:eastAsia=\"{east}\"/></w:rPr></w:rPrDefault>\
         <w:pPrDefault><w:pPr><w:spacing w:after=\"160\" w:line=\"320\" w:lineRule=\"auto\"/></w:pPr></w:pPrDefault></w:docDefaults>\n\
         <w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/><w:qFormat/></w:style>\n{}{}{}</w:styles>\n",
        head("Title", "Title", "<w:spacing w:before=\"2400\" w:after=\"480\"/><w:jc w:val=\"center\"/>", 44),
        head("Heading1", "heading 1", "<w:keepNext/><w:pageBreakBefore/><w:spacing w:before=\"240\" w:after=\"360\"/><w:outlineLvl w:val=\"0\"/>", 32),
        head("Heading2", "heading 2", "<w:keepNext/><w:spacing w:before=\"480\" w:after=\"240\"/><w:outlineLvl w:val=\"1\"/>", 26),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::book::export::tests::{parse_xml, tricky_book, unzip};

    #[test]
    fn docx_has_required_parts_and_parses() {
        let files = unzip(&render_docx(&tricky_book()).unwrap());
        assert_eq!(
            files.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(),
            ["[Content_Types].xml", "_rels/.rels", "word/document.xml", "word/_rels/document.xml.rels", "word/styles.xml"],
        );
        for (name, xml) in &files {
            parse_xml(name, xml);
        }
        // 고리와 형식 목록이 있는 파일을 가리킨다.
        for part in ["/word/document.xml", "/word/styles.xml"] {
            assert!(files[0].1.contains(&format!("PartName=\"{part}\"")), "{part}");
        }
        assert!(files[1].1.contains("Target=\"word/document.xml\"") && files[3].1.contains("Target=\"styles.xml\""));

        let (els, text) = parse_xml("document", &files[2].1);
        let used: Vec<&str> = els.iter().filter(|e| e.0 == "w:pStyle").map(|e| e.1.trim().strip_prefix("w:val=").unwrap()).collect();
        assert_eq!(used, ["Title", "Heading2", "Heading1", "Heading1", "Heading2", "Heading2", "Heading2", "Heading1", "Heading1"]);
        for id in ["Title", "Heading1", "Heading2"] {
            assert!(files[4].1.contains(&format!("w:styleId=\"{id}\"")), "{id} 모양이 없다");
        }
        for s in ["역 & <창고> \"이야기\"", "비가 왔다.둘째 줄", "  들여 쓴 문단 <b>\"그대로\"</b> ]]> &amp;", "셋째끝😀"] {
            assert!(text.contains(s), "{s}: {text}");
        }
        assert_eq!(els.iter().filter(|e| e.0 == "w:br").count(), 1, "문단 안의 줄바꿈");
        assert!(els.iter().filter(|e| e.0 == "w:t").all(|e| e.1.contains("xml:space=preserve")));
    }
}
