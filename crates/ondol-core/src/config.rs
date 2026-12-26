//! 환경 설정 (D-015): .env 파일(dotenvy) 또는 시스템 환경변수에서 읽는다.
//! 모든 키와 기본값은 .env.example 참고.

fn env_or(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_string())
}

/// 사용자별 하루 AI 호출 한도 (`AI_DAILY_LIMIT`, D-332).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiDailyLimit {
    /// 막지 않는다. 쓴 수는 그래도 센다.
    Unlimited,
    /// 하루에 이만큼. `0` 은 AI 금지다.
    Calls(u32),
}

impl AiDailyLimit {
    /// 적지 않았으면 한도 없음. 읽을 수 없는 값은 오류다 — 기동할 때 부른다.
    pub fn from_env() -> anyhow::Result<Self> {
        match std::env::var("AI_DAILY_LIMIT") {
            Ok(text) => text.parse(),
            Err(std::env::VarError::NotPresent) => Ok(Self::Unlimited),
            Err(std::env::VarError::NotUnicode(raw)) => raw.to_string_lossy().parse(),
        }
    }

    /// 오늘 `used` 번 불렀으면 더 부를 수 없는가.
    pub fn reached(self, used: u32) -> bool {
        self.calls().is_some_and(|limit| used >= limit)
    }

    /// 정한 횟수. 한도가 없으면 `None`.
    pub fn calls(self) -> Option<u32> {
        match self {
            Self::Unlimited => None,
            Self::Calls(n) => Some(n),
        }
    }
}

impl std::str::FromStr for AiDailyLimit {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> anyhow::Result<Self> {
        let value = text.trim();
        if value.is_empty() || value.eq_ignore_ascii_case("unlimited") {
            return Ok(Self::Unlimited);
        }
        value.parse().map(Self::Calls).map_err(|_| {
            anyhow::anyhow!("AI_DAILY_LIMIT 을 읽을 수 없습니다: {value:?} — 하루 호출 수(0 은 AI 금지)나 unlimited(한도 없음)를 적으세요")
        })
    }
}

/// 소셜 로그인 제공자 자격 (D-087). 엔드포인트/스코프는 제공자별 상수(handlers/social/mod.rs).
#[derive(Clone, Debug)]
pub struct OauthProviderCfg {
    /// kakao | naver | google
    pub provider: String,
    pub client_id: String,
    pub client_secret: String,
}

/// Apple 로그인 자격증명 (§11-1) — 미설정이면 기능 자체가 숨는다(뼈대 이식성, D-026).
#[derive(Clone, Default)]
pub struct AppleCfg {
    pub team_id: String,
    pub key_id: String,
    /// 웹 OIDC 용 서비스 id
    pub client_id: String,
    /// 앱 네이티브 시트가 쓰는 번들 id
    pub bundle_id: String,
    /// .p8 개인키 (PEM)
    pub private_key: String,
}

impl AppleCfg {
    /// 네 값이 모두 있는가 — 하나라도 없으면 서명을 만들 수 없으므로 기능을 노출하지 않는다.
    /// (`bundle_id` 는 웹 전용 구성도 있을 수 있어 필수가 아니다.)
    pub fn enabled(&self) -> bool {
        !self.team_id.is_empty()
            && !self.key_id.is_empty()
            && !self.client_id.is_empty()
            && !self.private_key.is_empty()
    }

    /// 받아들일 `aud` 후보 — 웹은 서비스 id, 앱 네이티브는 번들 id 다.
    /// 하나만 허용하면 두 경로 중 하나가 반드시 막힌다.
    pub fn audiences(&self) -> Vec<String> {
        let mut out = vec![self.client_id.clone()];
        if !self.bundle_id.is_empty() {
            out.push(self.bundle_id.clone());
        }
        out
    }
}

#[derive(Clone)]
pub struct Config {
    /// PostgreSQL 접속 문자열
    pub database_url: String,
    /// 서버 바인드 주소 (예: 127.0.0.1:3000, 0.0.0.0:8080)
    pub bind_addr: String,
    /// 요청 본문 최대 크기(MB) — 글 본문 + 첨부파일 **총 용량**의 상한(.env MAX_UPLOAD_MB).
    pub max_upload_mb: usize,
    /// 첨부파일 저장 디렉터리 (`storage_backend`가 `local`일 때의 루트)
    pub upload_dir: String,
    /// 업로드 저장 백엔드 (D-173) — `local`(기본) 또는 `s3`(S3 호환 오브젝트 스토리지).
    /// `s3`인데 feature `objectstore` 없이 빌드됐으면 **기동 실패**한다(조용한 강등 금지).
    pub storage_backend: String,
    /// S3 호환 저장소 설정 — `storage_backend=s3`일 때만 쓰인다.
    /// `s3_endpoint`는 AWS가 아닌 호환 스토리지(MinIO·R2·Wasabi)를 가리킬 때만 채운다.
    pub s3_bucket: String,
    pub s3_region: String,
    pub s3_endpoint: String,
    pub s3_access_key_id: String,
    pub s3_secret_access_key: String,
    /// 버킷 안의 접두사 — 로컬의 `upload_dir`에 대응한다(기본 `uploads`).
    pub s3_prefix: String,
    /// 업로드의 공개 주소(CDN·공개 버킷). 설정하면 `/uploads`가 여기로 **리다이렉트**하고,
    /// 비우면 앱이 읽어 스트리밍한다(비공개 버킷의 기본 동작).
    pub upload_public_base_url: String,
    /// 외부에서 접근하는 사이트 주소 (비밀번호 재설정 메일 링크 등에 사용)
    pub site_url: String,
    /// 채팅 앱의 커스텀 URL 스킴 (.env CHAT_APP_SCHEME, feature `chat`) — 초대 링크 웹
    /// 랜딩 페이지(`/chat/invite/{code}`)가 "앱에서 열기" 버튼을 만들 때 쓴다.
    /// 파생 사이트마다 앱 번들 id·스킴이 다르므로 하드코딩하지 않는다 (D-026 이식성).
    pub chat_app_scheme: String,
    /// 신뢰하는 프록시(LB) 목록 — 단일 IP("10.0.0.1") 또는 CIDR("10.0.0.0/24") 혼용 가능.
    /// 비어있지 않고 접속 IP가 여기 속하면 X-Forwarded-For에서 실제 클라이언트 IP를 복원한다 (D-025/D-027)
    pub trusted_proxies: Vec<ipnet::IpNet>,
    /// DB 커넥션 풀 최대 크기 (인스턴스 수 × 이 값 ≤ PG max_connections 가 되도록 운영)
    pub db_max_connections: u32,
    /// 프록시에서 HTTPS 종단 시 1로 설정 — 세션 쿠키에 Secure 속성을 붙인다
    pub session_secure: bool,
    /// Content-Security-Policy 헤더 값 (.env SECURITY_CSP) — 설정 시 그대로 모든 응답에 부착.
    /// 미설정(기본)이면 CSP 미전송 — 사이트마다 허용 출처(결제 PG SDK 등)가 달라 강제하지 않는다.
    pub security_csp: Option<String>,
    /// `/metrics`(Prometheus) 노출 여부 (.env METRICS_ENABLED, 기본 false) — 안전 기본값.
    /// 내부 지표 노출이므로 켜면 프록시에서 모니터링 호스트만 접근하도록 제한 권장(D-123).
    pub metrics_enabled: bool,
    /// 코어 템플릿 디렉터리 (D-031, 기본 "templates")
    pub template_dir: String,
    /// 사이트 템플릿 오버레이 디렉터리 (D-031) — 설정 시 같은 이름의 코어 템플릿을 덮어쓴다
    pub site_template_dir: Option<String>,
    /// 파생 사이트 i18n 오버레이 디렉터리 (D-146) — `<lang>.json` 이 코어 카탈로그를 키 단위로 덮어쓴다.
    /// 미설정이면 코어 문자열만 쓴다.
    pub site_i18n_dir: Option<String>,
    /// 사이트 시간대 (D-146) — IANA 이름. 표시(템플릿 `date` 필터)와 **업무일 계산**(예약 등)에 함께 쓴다.
    /// 기본 `Asia/Seoul`(기존 동작 보존). 잘못된 이름이면 기동 시 경고하고 기본으로 폴백한다.
    pub site_timezone: String,
    /// 정적 파일 디렉터리 (기본 "static")
    pub static_dir: String,
    /// 테마 패키지 디렉터리 (D-066, 기본 "themes") — `<themes_dir>/<id>/templates|assets`
    pub themes_dir: String,
    /// 스킨 패키지 디렉터리 (D-066, 기본 "skins") — `<skins_dir>/<id>/templates|assets`
    pub skins_dir: String,
    /// 앱 시크릿 (.env APP_SECRET) — AI API 키 등 민감정보 DB 암호화에 사용 (D-070 재설계).
    /// 비어 있으면 키 암호화 기능 비활성(로컬 모델은 키가 없어 무관).
    pub app_secret: String,
    /// 소셜 로그인 제공자 설정 (D-087) — OAUTH_{KAKAO|NAVER|GOOGLE}_CLIENT_ID/SECRET가
    /// 둘 다 있으면 활성. 미설정 제공자는 로그인 화면에 노출되지 않는다(뼈대 이식성, D-026).
    pub oauth: Vec<OauthProviderCfg>,
    /// 기본 UI 언어 (.env DEFAULT_LANG, **미설정 시 "en"**) — 세션 미선택 방문자가 처음 보는 언어 (D-075/D-095).
    /// 파생 사이트가 국내향이면 `.env`에 `DEFAULT_LANG=ko`로 덮어쓴다. i18n/<lang>.json 카탈로그 존재 언어만 유효.
    pub default_lang: String,
    /// 사용자별 **일일 LLM 호출** 한도 (AI_DAILY_LIMIT, 기본 한도 없음) — D-064/D-090/D-149/D-332.
    /// 관리자 보조·GEO·저작 스튜디오(집필·퇴고·목차·비평·바이블)에 모두 적용된다.
    /// 세는 단위는 요청이 아니라 **generate 호출 1회**(`ai_usage_daily`). 0이면 사용 금지.
    pub ai_daily_limit: AiDailyLimit,
    /// AI 요청 타임아웃(초) (AI_TIMEOUT_SECS, 기본 300) — 로컬 LLM의 긴 출력 대비. D-090.
    pub ai_timeout_secs: u64,
    /// Typst CLI 경로 (TYPST_BIN, 기본 "typst") — 스튜디오 PDF 발행. D-090.
    pub typst_bin: String,
    /// 느린 요청 WARN 승격 임계값(ms) (SLOW_REQUEST_MS, 기본 500) — 요청 지연 계측(D-074). D-090.
    pub slow_request_ms: u128,
    /// Apple 로그인 설정 (§11-1) — 네 값이 **모두** 있어야 활성된다.
    ///
    /// 카카오·네이버·구글과 형태가 다르다: Apple 의 `client_secret` 은 정적 문자열이 아니라
    /// 개인키(.p8)로 서명한 ES256 JWT 이고 런타임에 만든다. 그래서 `oauth` 목록에 못 들어간다.
    ///
    /// - `APPLE_TEAM_ID` — 개발자 팀 id (JWT 의 `iss`)
    /// - `APPLE_KEY_ID` — .p8 키의 식별자 (JWT 헤더의 `kid`)
    /// - `APPLE_CLIENT_ID` — **웹용 서비스 id** (웹 OIDC 왕복의 `client_id`·`aud`)
    /// - `APPLE_BUNDLE_ID` — **앱 번들 id**. 네이티브 시트가 준 토큰은 이 값이 `aud` 다.
    ///   비어 있으면 서비스 id 만 허용한다 — 두 경로의 `aud` 가 다르므로 둘 다 알아야 한다.
    /// - `APPLE_PRIVATE_KEY` — .p8 파일 내용(PEM). 줄바꿈을 `\n` 으로 넣어도 읽는다.
    pub apple: AppleCfg,
    /// Cloudflare Turnstile 사이트 키 (TURNSTILE_SITE_KEY, 공개값) — D-091. 시크릿과 둘 다
    /// 있어야 관리자 캡차 선택지에 turnstile이 노출된다(뼈대 이식성 — 미설정 시 기능 자체가 숨음, D-026).
    pub turnstile_site_key: String,
    /// Cloudflare Turnstile 시크릿 키 (TURNSTILE_SECRET_KEY) — siteverify 검증용. D-091.
    pub turnstile_secret_key: String,
    /// Redis 접속 주소 (REDIS_URL) — 예약·예매 경합 중재(D-104). **미설정 시 InMemory**
    /// 스토어로 동작한다(단일 서버 R1). 설정 시 접속 실패는 기동 실패(조용한 강등 금지).
    pub redis_url: String,
    /// 좌석 선점 유효시간(초) (RESERVE_HOLD_TTL_SECS, 기본 120) — TTL 만료 = 좌석 자동 복귀.
    /// 결제 목 게이트웨이 등록 여부 (통합 테스트 전용, D-164).
    /// 예전에는 `registry()` 가 **요청마다** `std::env::var("PAY_MOCK")` 를 읽어
    /// D-090("env 읽기는 config 와 컴포지션 루트에만")이 깨져 있었다.
    pub pay_mock: bool,
    pub reserve_hold_ttl_secs: u64,
    /// 대기열 초당 입장 허가 수 (RESERVE_ADMIT_PER_SEC, 기본 50) — admission 워커의 유량.
    pub reserve_admit_per_sec: u32,
    /// 입장권 유효시간(초) (RESERVE_ADMISSION_TTL_SECS, 기본 600).
    pub reserve_admission_ttl_secs: u64,
    /// 슬롯당 1인 최대 동시 선점 수 (RESERVE_MAX_HOLDS_PER_USER, 기본 4).
    pub reserve_max_holds_per_user: u32,
    /// ML 분류 모델 디렉터리 (ML_MODEL_DIR, 기본 "models") — scripts/ml이 학습해 낸 *.json 로드처.
    /// 미존재/모델 없음 시 로컬 분류 비활성(기본 OFF, 뼈대 이식성 D-026). D-136 Phase 3.
    pub ml_model_dir: String,
}

impl Config {
    pub fn from_env() -> Self {
        Self {
            database_url: env_or(
                "DATABASE_URL",
                "postgres://ondol:ondol@localhost:5432/ondol",
            ),
            bind_addr: env_or("BIND_ADDR", "127.0.0.1:3000"),
            max_upload_mb: env_or("MAX_UPLOAD_MB", "20").parse().unwrap_or(20),
            upload_dir: env_or("UPLOAD_DIR", "uploads"),
            storage_backend: env_or("STORAGE_BACKEND", "local").trim().to_lowercase(),
            s3_bucket: env_or("S3_BUCKET", ""),
            s3_region: env_or("S3_REGION", "us-east-1"),
            s3_endpoint: env_or("S3_ENDPOINT", ""),
            s3_access_key_id: env_or("S3_ACCESS_KEY_ID", ""),
            s3_secret_access_key: env_or("S3_SECRET_ACCESS_KEY", ""),
            s3_prefix: env_or("S3_PREFIX", "uploads"),
            upload_public_base_url: env_or("UPLOAD_PUBLIC_BASE_URL", "")
                .trim_end_matches('/')
                .to_string(),
            site_url: env_or("SITE_URL", "http://127.0.0.1:3000"),
            chat_app_scheme: env_or("CHAT_APP_SCHEME", "ondolchat"),
            trusted_proxies: env_or("TRUSTED_PROXIES", "")
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .filter_map(|s| {
                    // CIDR("10.0.0.0/24") 우선, 아니면 단일 IP("10.0.0.1" → /32 또는 /128)
                    s.parse::<ipnet::IpNet>()
                        .ok()
                        .or_else(|| s.parse::<std::net::IpAddr>().ok().map(ipnet::IpNet::from))
                })
                .collect(),
            db_max_connections: env_or("DB_MAX_CONNECTIONS", "10").parse().unwrap_or(10),
            session_secure: matches!(env_or("SESSION_SECURE", "0").as_str(), "1" | "true"),
            security_csp: {
                let v = env_or("SECURITY_CSP", "");
                let v = v.trim();
                if v.is_empty() { None } else { Some(v.to_string()) }
            },
            metrics_enabled: matches!(env_or("METRICS_ENABLED", "0").as_str(), "1" | "true"),
            template_dir: env_or("TEMPLATE_DIR", "templates"),
            site_template_dir: std::env::var("SITE_TEMPLATE_DIR")
                .ok()
                .filter(|s| !s.trim().is_empty()),
            site_i18n_dir: std::env::var("SITE_I18N_DIR")
                .ok()
                .filter(|s| !s.trim().is_empty()),
            site_timezone: env_or("SITE_TIMEZONE", "Asia/Seoul"),
            static_dir: env_or("STATIC_DIR", "static"),
            themes_dir: env_or("THEMES_DIR", "themes"),
            skins_dir: env_or("SKINS_DIR", "skins"),
            app_secret: env_or("APP_SECRET", ""),
            oauth: ["kakao", "naver", "google"]
                .iter()
                .filter_map(|p| {
                    let up = p.to_uppercase();
                    let id = std::env::var(format!("OAUTH_{up}_CLIENT_ID")).ok()?;
                    let secret = std::env::var(format!("OAUTH_{up}_CLIENT_SECRET")).ok()?;
                    (!id.trim().is_empty() && !secret.trim().is_empty()).then(|| OauthProviderCfg {
                        provider: p.to_string(),
                        client_id: id.trim().to_string(),
                        client_secret: secret.trim().to_string(),
                    })
                })
                .collect(),
            apple: AppleCfg {
                team_id: env_or("APPLE_TEAM_ID", "").trim().to_string(),
                key_id: env_or("APPLE_KEY_ID", "").trim().to_string(),
                client_id: env_or("APPLE_CLIENT_ID", "").trim().to_string(),
                bundle_id: env_or("APPLE_BUNDLE_ID", "").trim().to_string(),
                // .env 는 여러 줄 값을 담기 어렵다 — `\n` 리터럴을 실제 줄바꿈으로 되돌린다.
                // 그러지 않으면 PEM 이 한 줄로 들어와 키 파싱이 실패하고, 원인은 로그에 안 보인다.
                private_key: env_or("APPLE_PRIVATE_KEY", "").replace("\\n", "\n"),
            },
            default_lang: env_or("DEFAULT_LANG", "en"),
            // 잘못 적은 값은 기동할 때 이미 멈춘다(startup::run). 그 길을 지나지 않는 도구에서는 부르지 않는 쪽으로 읽는다.
            ai_daily_limit: AiDailyLimit::from_env().unwrap_or(AiDailyLimit::Calls(0)),
            ai_timeout_secs: env_or("AI_TIMEOUT_SECS", "300")
                .parse()
                .ok()
                .filter(|n: &u64| *n > 0)
                .unwrap_or(300),
            typst_bin: {
                let b = env_or("TYPST_BIN", "typst");
                let b = b.trim();
                if b.is_empty() { "typst".into() } else { b.to_string() }
            },
            slow_request_ms: env_or("SLOW_REQUEST_MS", "500").parse().unwrap_or(500),
            turnstile_site_key: env_or("TURNSTILE_SITE_KEY", "").trim().to_string(),
            turnstile_secret_key: env_or("TURNSTILE_SECRET_KEY", "").trim().to_string(),
            redis_url: env_or("REDIS_URL", "").trim().to_string(),
            pay_mock: env_or("PAY_MOCK", "0") == "1",
            reserve_hold_ttl_secs: env_or("RESERVE_HOLD_TTL_SECS", "120").parse().unwrap_or(120),
            reserve_admit_per_sec: env_or("RESERVE_ADMIT_PER_SEC", "50").parse().unwrap_or(50),
            reserve_admission_ttl_secs: env_or("RESERVE_ADMISSION_TTL_SECS", "600")
                .parse()
                .unwrap_or(600),
            reserve_max_holds_per_user: env_or("RESERVE_MAX_HOLDS_PER_USER", "4")
                .parse()
                .unwrap_or(4),
            ml_model_dir: env_or("ML_MODEL_DIR", "models"),
        }
    }

    pub fn max_body_bytes(&self) -> usize {
        self.max_upload_mb * 1024 * 1024
    }

    /// AI 요청 타임아웃 — `ai_timeout_secs`를 Duration으로.
    pub fn ai_timeout(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.ai_timeout_secs)
    }

    /// Turnstile 사용 가능 여부 — 사이트 키·시크릿이 둘 다 설정돼야 한다 (D-091).
    pub fn turnstile_enabled(&self) -> bool {
        !self.turnstile_site_key.is_empty() && !self.turnstile_secret_key.is_empty()
    }
}

impl Config {
    /// 설정된 시간대를 파싱한다 (D-146). 잘못된 이름이면 경고 후 `Asia/Seoul` 로 폴백한다 —
    /// 시간대는 예약 업무일 계산에 쓰이므로 조용히 UTC 로 떨어지면 하루가 밀린다.
    pub fn timezone(&self) -> chrono_tz::Tz {
        self.site_timezone.parse::<chrono_tz::Tz>().unwrap_or_else(|_| {
            tracing::warn!(
                tz = %self.site_timezone,
                "SITE_TIMEZONE 을 해석할 수 없어 Asia/Seoul 로 폴백합니다"
            );
            chrono_tz::Asia::Seoul
        })
    }
}

#[cfg(test)]
mod tz_tests {
    use super::*;

    fn cfg(tz: &str) -> Config {
        let mut c = Config::from_env();
        c.site_timezone = tz.to_string();
        c
    }

    #[test]
    fn parses_iana_names() {
        assert_eq!(cfg("Asia/Seoul").timezone(), chrono_tz::Asia::Seoul);
        assert_eq!(cfg("America/New_York").timezone(), chrono_tz::America::New_York);
        assert_eq!(cfg("UTC").timezone(), chrono_tz::UTC);
    }

    #[test]
    fn falls_back_to_seoul_on_garbage() {
        // 조용히 UTC 로 떨어지면 예약 업무일이 하루 밀린다 — 기존 동작(KST)으로 폴백한다.
        assert_eq!(cfg("Not/AZone").timezone(), chrono_tz::Asia::Seoul);
        assert_eq!(cfg("").timezone(), chrono_tz::Asia::Seoul);
    }
}

#[cfg(test)]
mod ai_limit_tests {
    use super::AiDailyLimit::{self, Calls, Unlimited};

    #[test]
    fn reads_unlimited_numbers_and_blank() {
        for (text, expected) in [
            ("unlimited", Unlimited),
            ("UNLIMITED", Unlimited),
            (" Unlimited ", Unlimited),
            // 적지 않은 것과 같다 — `AI_DAILY_LIMIT=` 만 남긴 줄이나 compose 의 빈 대입.
            ("", Unlimited),
            ("  ", Unlimited),
            ("0", Calls(0)),
            ("1", Calls(1)),
            ("50", Calls(50)),
            (" 200 ", Calls(200)),
            ("4294967295", Calls(u32::MAX)),
        ] {
            assert_eq!(text.parse::<AiDailyLimit>().unwrap(), expected, "{text:?}");
        }
    }

    /// 잘못 적은 값은 한도 없음으로도 50 으로도 읽지 않는다 — 까닭과 적은 값을 말하고 기동을 멈춘다.
    #[test]
    fn refuses_what_it_cannot_read() {
        for text in ["-1", "50회", "5O", "1.5", "1,000", "4294967296", "none", "off", "unlimitted", "５０"] {
            let why = text.parse::<AiDailyLimit>().unwrap_err().to_string();
            assert!(why.contains("AI_DAILY_LIMIT") && why.contains(text) && why.contains("unlimited"), "{text}: {why}");
        }
        assert!(include_str!("startup.rs").contains("config::AiDailyLimit::from_env()?;"), "기동할 때 확인하지 않는다");
    }

    #[test]
    fn reached_only_at_a_number() {
        for (limit, used, reached) in [
            (Unlimited, 0, false),
            (Unlimited, u32::MAX, false),
            (Calls(0), 0, true),
            (Calls(3), 2, false),
            (Calls(3), 3, true),
            (Calls(3), 4, true),
        ] {
            assert_eq!(limit.reached(used), reached, "{limit:?} {used}");
        }
    }
}
