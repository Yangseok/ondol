//! 환경 설정 (D-015): .env 파일(dotenvy) 또는 시스템 환경변수에서 읽는다.
//! 모든 키와 기본값은 .env.example 참고.

fn env_or(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_string())
}

#[derive(Clone)]
pub struct Config {
    /// PostgreSQL 접속 문자열
    pub database_url: String,
    /// 서버 바인드 주소 (예: 127.0.0.1:3000, 0.0.0.0:8080)
    pub bind_addr: String,
    /// 요청 본문 최대 크기(MB) — 파일 첨부 총 용량의 상한
    pub max_upload_mb: usize,
    /// 첨부파일 저장 디렉터리
    pub upload_dir: String,
    /// 외부에서 접근하는 사이트 주소 (비밀번호 재설정 메일 링크 등에 사용)
    pub site_url: String,
}

impl Config {
    pub fn from_env() -> Self {
        Self {
            database_url: env_or(
                "DATABASE_URL",
                "postgres://rboard:rboard@localhost:5432/rboard",
            ),
            bind_addr: env_or("BIND_ADDR", "127.0.0.1:3000"),
            max_upload_mb: env_or("MAX_UPLOAD_MB", "20").parse().unwrap_or(20),
            upload_dir: env_or("UPLOAD_DIR", "uploads"),
            site_url: env_or("SITE_URL", "http://127.0.0.1:3000"),
        }
    }

    pub fn max_body_bytes(&self) -> usize {
        self.max_upload_mb * 1024 * 1024
    }
}
