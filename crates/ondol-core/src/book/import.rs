//! 원고 가져오기 (D-328) — 올린 파일을 글로 읽고, 나눈 회차를 목차 맨 끝에 붙인다.
//!
//! 이미 있는 회차는 읽지도 바꾸지도 않는다. 나누는 규칙은 [`crate::domain::manuscript`] 에 있다.

use sqlx::PgConnection;

use crate::domain::manuscript::ImportChapter;

/// 글로 읽을 수 없는 파일.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeError {
    Unknown,
}

/// 글자 파일이 아닌 것의 머리 — 앞부분이 글자로만 되어 있어 아래의 제어 문자 검사를 지나칠 수 있는 형식이다.
const NOT_TEXT: [&[u8]; 3] = [b"PK\x03\x04", b"%PDF-", b"{\\rtf"];

/// 파일 내용만 보고 글자를 읽는다 → (LF 로 맞춘 글, 인코딩 이름).
///
/// 확장자는 믿지 않는다. 앞머리 표시(BOM) → UTF-8 → CP949 순서로, 한 글자도 틀리지 않게 읽히는 것만 받는다.
/// 줄바꿈과 탭이 아닌 제어 문자가 있으면 글자 파일이 아니다.
pub fn decode_text(bytes: &[u8]) -> Result<(String, &'static str), DecodeError> {
    use encoding_rs::{Encoding, EUC_KR, UTF_8};
    if NOT_TEXT.iter().any(|head| bytes.starts_with(head)) {
        return Err(DecodeError::Unknown);
    }
    let (encoding, body) = match Encoding::for_bom(bytes) {
        Some((e, len)) => (e, &bytes[len..]),
        None if std::str::from_utf8(bytes).is_ok() => (UTF_8, bytes),
        None => (EUC_KR, bytes),
    };
    let text = encoding.decode_without_bom_handling_and_without_replacement(body).ok_or(DecodeError::Unknown)?;
    let text = crate::domain::text::normalize_newlines(&text).replace(['\u{b}', '\u{c}'], "\n");
    if text.contains(|c: char| c.is_control() && c != '\n' && c != '\t') {
        return Err(DecodeError::Unknown);
    }
    let name = match encoding {
        e if e == UTF_8 => "UTF-8",
        e if e == EUC_KR => "CP949",
        _ => "UTF-16",
    };
    Ok((text, name))
}

/// 가져온 결과. 번호는 책 전체에서 몇 번째 회차인지(1부터)다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Imported {
    pub first_no: i64,
    pub last_no: i64,
    pub visibility: ImportBase,
}

/// 가져오기 전의 책 — 있는 회차 수와 독자에게 보이는 정도.
#[derive(Clone, Copy, Debug, PartialEq, Eq, sqlx::FromRow)]
pub struct ImportBase {
    pub sections: i64,
    /// 공개 중인가 — 그렇다면 가져온 회차와 장의 **제목**이 독자 목차에 바로 나온다.
    pub public: bool,
    /// 가져온 회차의 본문이 저절로 열리지 않게 새로 정할 공개 범위(D-149). 지금 범위로 충분하면 None.
    pub public_upto: Option<i64>,
}

pub async fn import_base(conn: &mut PgConnection, project_id: i64) -> Result<ImportBase, sqlx::Error> {
    sqlx::query_as(
        "SELECT c.n AS sections, p.status='published' AS public,
                CASE WHEN p.status='published' AND (p.published_upto IS NULL OR p.published_upto > c.n) THEN c.n END AS public_upto
           FROM book_projects p,
                (SELECT COUNT(*) AS n FROM book_nodes WHERE project_id=$1 AND kind='section') c
          WHERE p.id=$1",
    )
    .bind(project_id)
    .fetch_one(conn)
    .await
}

/// 가져오기가 커밋될 때까지 이 책의 공개 설정과 AI 잡을 멈춰 세운다 — 앞선 변경은 커밋되기를 기다리고, 뒤의 것은
/// 우리를 기다린다(잡을 넣으려면 외래 키가 책 행을 잡아야 한다).
///
/// 다른 트랜잭션은 책 행을 절 다음에 잠근다. 가져오기는 이 뒤로 새 행만 넣고 있던 절을 기다리지 않으므로 서로를
/// 기다리며 멈추지 않는다.
pub async fn lock_for_import(tx: &mut PgConnection, project_id: i64) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT id FROM book_projects WHERE id=$1 FOR UPDATE").bind(project_id).execute(tx).await?;
    Ok(())
}

/// 나눈 장과 회차를 목차 맨 끝에 붙인다. 부르는 쪽이 목차 잠금과 [`lock_for_import`] 를 잡은 트랜잭션을 준다.
///
/// 글이 있는 회차는 사람이 쓴 글(`drafted`)로 버전과 함께, 글이 없는 회차는 빈 자리(`pending`)로 들어간다.
pub async fn import_sections(
    tx: &mut PgConnection,
    project_id: i64,
    chapters: &[ImportChapter],
) -> anyhow::Result<Imported> {
    let base = import_base(&mut *tx, project_id).await?;
    if base.public_upto.is_some() {
        sqlx::query("UPDATE book_projects SET published_upto=$2 WHERE id=$1")
            .bind(project_id)
            .bind(base.public_upto)
            .execute(&mut *tx)
            .await?;
    }
    let mut at: i64 = sqlx::query_scalar("SELECT COALESCE(MAX(order_index), -1) + 1 FROM book_nodes WHERE project_id=$1")
        .bind(project_id)
        .fetch_one(&mut *tx)
        .await?;
    let mut chapter_at = Vec::with_capacity(chapters.len());
    let (mut parent_at, mut section_at, mut titles, mut bodies) = (vec![], vec![], vec![], vec![]);
    for c in chapters {
        chapter_at.push(at);
        for s in &c.sections {
            parent_at.push(chapter_at[chapter_at.len() - 1]);
            at += 1;
            section_at.push(at);
            titles.push(s.title.as_str());
            bodies.push(s.body.as_str());
        }
        at += 1;
    }
    sqlx::query(
        "INSERT INTO book_nodes (project_id, parent_id, order_index, depth, kind, title)
         SELECT $1, NULL, c.at, 0, 'chapter', c.title FROM unnest($2::bigint[], $3::text[]) AS c(at, title)",
    )
    .bind(project_id)
    .bind(chapter_at)
    .bind(chapters.iter().map(|c| c.title.as_str()).collect::<Vec<_>>())
    .execute(&mut *tx)
    .await?;
    let count = titles.len() as i64;
    sqlx::query(
        "WITH added AS (
             INSERT INTO book_nodes (project_id, parent_id, order_index, depth, kind, title, content, char_count, target_chars, status)
             SELECT $1, c.id, i.at, 1, 'section', i.title, i.body, char_length(i.body), 2000,
                    CASE WHEN i.body = '' THEN 'pending' ELSE 'drafted' END
               FROM unnest($2::bigint[], $3::bigint[], $4::text[], $5::text[]) AS i(parent_at, at, title, body)
               JOIN book_nodes c ON c.project_id=$1 AND c.kind='chapter' AND c.order_index=i.parent_at
              ORDER BY i.at
             RETURNING id, content)
         INSERT INTO book_node_revisions (node_id, content, source, reason)
         SELECT id, content, 'human', 'st.rev.imported' FROM added WHERE content <> '' ORDER BY id",
    )
    .bind(project_id)
    .bind(parent_at)
    .bind(section_at)
    .bind(titles)
    .bind(bodies)
    .execute(&mut *tx)
    .await?;
    Ok(Imported { first_no: base.sections + 1, last_no: base.sections + count, visibility: base })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{rngs::StdRng, Rng, RngCore, SeedableRng};

    const TEXT: &str = "제1화 막차\n\n비가 왔다. “끝” 😀";

    fn utf16(s: &str, unit: fn(u16) -> [u8; 2]) -> Vec<u8> {
        std::iter::once(0xFEFF).chain(s.encode_utf16()).flat_map(unit).collect()
    }

    #[test]
    fn decode_utf8_bom_cp949_utf16() {
        let crlf = TEXT.replace('\n', "\r\n");
        for (bytes, name) in [
            (TEXT.as_bytes().to_vec(), "UTF-8"),
            (crlf.as_bytes().to_vec(), "UTF-8"),
            ([b"\xEF\xBB\xBF", crlf.as_bytes()].concat(), "UTF-8"),
            (utf16(&crlf, u16::to_le_bytes), "UTF-16"),
            (utf16(&crlf, u16::to_be_bytes), "UTF-16"),
        ] {
            assert_eq!(decode_text(&bytes), Ok((TEXT.to_string(), name)), "{name} {:?}", &bytes[..4]);
        }
        // CP949 에만 있는 글자(똠·펲)까지 — EUC-KR 표에는 없다.
        let korean = "제1화 똠방각하\n펲시와 “따옴표”";
        let (cp949, _, lossy) = encoding_rs::EUC_KR.encode(korean);
        assert!(!lossy);
        assert_eq!(decode_text(&cp949), Ok((korean.to_string(), "CP949")));
        assert_eq!(decode_text(b""), Ok((String::new(), "UTF-8")));
        // 옛 편집기가 쪽 나눔으로 넣는 글자는 줄바꿈으로 본다.
        assert_eq!(decode_text(b"a\x0cb\x0bc\td"), Ok(("a\nb\nc\td".to_string(), "UTF-8")));
    }

    /// 확장자가 .txt 여도 내용이 글이 아니면 받지 않는다. 압축을 풀거나 XML 을 읽는 일은 없다.
    #[test]
    fn undecodable_file_is_refused() {
        let zip = {
            let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            z.start_file("../../etc/passwd", zip::write::FileOptions::<()>::default()).unwrap();
            std::io::Write::write_all(&mut z, &[0u8; 1 << 20]).unwrap();
            z.finish().unwrap().into_inner()
        };
        let no_bom: Vec<u8> = TEXT.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let cut_utf16 = { let mut b = utf16(TEXT, u16::to_le_bytes); b.pop(); b };
        for (what, bytes) in [
            ("압축 파일", zip.as_slice()),
            ("깨진 압축 파일", &zip[..zip.len() / 2]),
            ("PNG", b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"),
            ("PDF", b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n1 0 obj\n"),
            ("표시 없는 UTF-16", &no_bom),
            ("중간에 끊긴 UTF-16", &cut_utf16),
            ("짝 없는 서로게이트", b"\xff\xfe\x00\xd8a\x00"),
            ("중간에 끊긴 UTF-8", "가나다".as_bytes().split_last().unwrap().1),
            ("CP949 표에 없는 바이트", b"abc \xff\xff def"),
            ("NUL", b"a\0b"),
            ("제어 문자", b"a\x01b"),
        ] {
            assert_eq!(decode_text(bytes), Err(DecodeError::Unknown), "{what}");
        }
    }

    /// 아무 바이트나 넣어도 멈추지 않고, 통과한 글에는 DB·XML 이 받지 못하는 글자가 없다.
    #[test]
    fn random_bytes_never_panic_or_leak_control_characters() {
        let mut rng = StdRng::seed_from_u64(328);
        for _ in 0..20_000 {
            let mut b = vec![0u8; rng.gen_range(0..24)];
            rng.fill_bytes(&mut b);
            if let Ok((text, _)) = decode_text(&b) {
                assert!(!text.contains(|c: char| c.is_control() && c != '\n' && c != '\t'), "{b:?} → {text:?}");
            }
        }
    }
}
