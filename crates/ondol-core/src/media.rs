//! 업로드 이미지 정규화 (D-099) — 긴 변 상한으로 축소 + JPEG 재인코딩해 저장 용량/픽셀을 줄인다.
//!
//! 클라이언트(브라우저 Canvas, `static/upload-optim.js`)가 전송 전에 1차로 줄이지만,
//! JS 미동작·API 클라이언트·에디터 붙여넣기 등 클라이언트를 신뢰할 수 없는 경로를 위한
//! **서버측 백스톱**이다. 두 저장 경로(게시글 첨부 `write.rs`, 에디터 이미지 `upload.rs`)가
//! 같은 규칙을 공유한다.
//!
//! CPU 바운드라 반드시 `spawn_blocking`에서 호출한다 — bcrypt(D-062)와 동형으로,
//! 큰 이미지 디코딩/리사이즈가 async 런타임의 워커 스레드를 점유해 읽기 응답성을 떨어뜨리지 않도록.

use image::{ImageDecoder, ImageReader};
use std::io::Cursor;

/// 긴 변(가로·세로 중 큰 쪽) 상한(px). 이보다 크면 비율 유지 축소.
pub const MAX_EDGE: u32 = 2048;
/// JPEG 재인코딩 품질(0~100). 82 ≈ 육안 무손실에 가까우면서 용량 큰 폭 절감.
pub const JPEG_QUALITY: u8 = 82;

/// 파일명 확장자가 서버측 정규화 대상 래스터 이미지인지.
/// GIF는 애니메이션 프레임 손실을 피해 대상에서 제외한다(원본 그대로 저장).
pub fn is_raster(filename: &str) -> bool {
    let ext = filename.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "webp")
}

/// 이미지 바이트를 긴 변 [`MAX_EDGE`] 이하로 축소하고 JPEG로 재인코딩한다.
///
/// - 이미 충분히 작거나(픽셀 상한 이내) 디코딩 실패면 `None` → 호출측이 원본을 그대로 저장.
/// - `Some(_)` 반환 시 항상 JPEG이므로 저장 파일명 확장자를 `.jpg`로 맞춰야 한다.
/// - EXIF 방향(Orientation)을 디코드 시 적용해 세로 사진이 눕지 않게 한다.
pub fn shrink_to_jpeg(bytes: &[u8]) -> Option<Vec<u8>> {
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut decoder = reader.into_decoder().ok()?;
    let orientation = decoder.orientation().ok();
    let mut img = image::DynamicImage::from_decoder(decoder).ok()?;
    if let Some(o) = orientation {
        img.apply_orientation(o);
    }

    let (w, h) = (img.width(), img.height());
    if w.max(h) <= MAX_EDGE {
        return None; // 픽셀이 이미 충분히 작음 — 불필요한 재인코딩(화질 손실)을 피한다
    }

    // resize는 지정한 경계(MAX_EDGE×MAX_EDGE) 안에 비율을 유지해 맞춘다.
    let resized = img.resize(MAX_EDGE, MAX_EDGE, image::imageops::FilterType::Lanczos3);
    let rgb = resized.to_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY)
        .encode_image(&rgb)
        .ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, RgbImage};

    fn png_of(w: u32, h: u32) -> Vec<u8> {
        let img = DynamicImage::ImageRgb8(RgbImage::from_pixel(w, h, image::Rgb([120, 90, 60])));
        let mut buf = Vec::new();
        img.write_to(&mut Cursor::new(&mut buf), image::ImageFormat::Png)
            .unwrap();
        buf
    }

    #[test]
    fn oversize_image_is_shrunk_to_jpeg_within_max_edge() {
        let src = png_of(4000, 3000);
        let out = shrink_to_jpeg(&src).expect("초과 이미지는 축소돼야 한다");
        // JPEG 매직 바이트
        assert_eq!(&out[..2], &[0xFF, 0xD8], "JPEG로 재인코딩");
        let decoded = ImageReader::new(Cursor::new(&out))
            .with_guessed_format()
            .unwrap()
            .decode()
            .unwrap();
        assert!(decoded.width().max(decoded.height()) <= MAX_EDGE, "긴 변 상한 이내");
        assert_eq!(decoded.width(), MAX_EDGE, "가로가 긴 사진이라 가로=2048");
        assert!(out.len() < src.len(), "용량이 줄어야 한다");
    }

    #[test]
    fn small_image_is_left_untouched() {
        let src = png_of(800, 600);
        assert!(shrink_to_jpeg(&src).is_none(), "상한 이내 이미지는 재인코딩하지 않음");
    }

    #[test]
    fn garbage_bytes_return_none() {
        assert!(shrink_to_jpeg(b"not an image at all").is_none());
    }

    #[test]
    fn is_raster_excludes_gif_and_non_images() {
        assert!(is_raster("a.JPG"));
        assert!(is_raster("photo.jpeg"));
        assert!(is_raster("b.png"));
        assert!(is_raster("c.webp"));
        assert!(!is_raster("anim.gif"), "GIF는 애니메이션 보존 위해 제외");
        assert!(!is_raster("doc.pdf"));
        assert!(!is_raster("noext"));
    }
}

/// 업로드 저장 시 **위험한 확장자**인가 (D-142).
///
/// `/uploads` 는 `ServeDir` 로 서빙되고 Content-Type 을 확장자로 정하므로,
/// `.html`·`.svg` 는 **우리 출처에서 실행되는 문서**가 된다 —
/// 익명~일반 회원이 첨부만으로 임의 스크립트를 심을 수 있는 Stored XSS 경로다.
/// 재인코딩 대상(jpg/png/webp, [`is_raster`])이 아닌 파일 중 이 목록에 걸리면 저장을 거부한다.
///
/// 화이트리스트가 아니라 **차단 목록**인 이유: 첨부는 임의 파일(zip·hwp·psd…)을 허용하는 기능이라
/// 화이트리스트로는 정상 사용을 계속 막게 된다. 실행 위험이 있는 유형만 정확히 걷어낸다.
/// (서빙 측 `Content-Disposition: attachment` 와 **두 겹**으로 방어한다.)
pub fn is_dangerous_upload_ext(filename: &str) -> bool {
    let ext = filename.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    matches!(
        ext.as_str(),
        // 브라우저가 우리 출처의 문서로 실행하는 것들
        "html" | "htm" | "xhtml" | "shtml" | "xml" | "svg" | "svgz" | "mhtml" | "mht"
        // 스크립트·스타일 (직접 실행되진 않아도 다른 페이지에 끌어다 쓸 수 있다)
        | "js" | "mjs" | "cjs" | "css"
        // 서버가 실행할 수 있는 것들(파생 배포가 정적 서버를 앞에 두는 경우 대비)
        | "php" | "phtml" | "php3" | "php4" | "php5" | "phar" | "jsp" | "jspx" | "asp" | "aspx" | "cgi" | "pl"
        // 브라우저·OS 가 다루는 실행/설정 파일
        | "swf" | "jar" | "hta" | "htaccess"
    )
}

#[cfg(test)]
mod dangerous_ext_tests {
    use super::is_dangerous_upload_ext;

    #[test]
    fn blocks_documents_that_execute_in_our_origin() {
        for f in ["a.html", "a.HTM", "a.svg", "a.xhtml", "a.js", "a.mjs", "a.css", "a.xml"] {
            assert!(is_dangerous_upload_ext(f), "{f} 는 거부돼야 한다");
        }
    }

    #[test]
    fn blocks_server_executable_extensions() {
        for f in ["a.php", "a.phtml", "a.jsp", "a.aspx", "a.cgi", "a.pl", "a.phar"] {
            assert!(is_dangerous_upload_ext(f), "{f} 는 거부돼야 한다");
        }
    }

    #[test]
    fn allows_ordinary_attachments() {
        for f in ["a.zip", "a.pdf", "a.hwp", "a.xlsx", "a.png", "a.txt", "a.mp4", "noext"] {
            assert!(!is_dangerous_upload_ext(f), "{f} 는 허용돼야 한다");
        }
    }

    #[test]
    fn is_case_insensitive_and_uses_last_segment() {
        assert!(is_dangerous_upload_ext("evil.PhP"));
        // 이중 확장자는 마지막이 기준 — 서빙 Content-Type 을 정하는 것도 마지막이다
        assert!(is_dangerous_upload_ext("report.pdf.html"));
        assert!(!is_dangerous_upload_ext("report.html.pdf"));
    }
}
