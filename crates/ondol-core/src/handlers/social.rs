//! 소셜 로그인 (D-087) — 카카오/네이버/구글 OAuth2 authorization code.
//!
//! 키는 .env(`OAUTH_{KAKAO|NAVER|GOOGLE}_CLIENT_ID/SECRET`)로 주입되고, 미설정 제공자는
//! 로그인 화면에 노출되지 않는다(뼈대 이식성, D-026). 엔드포인트/스코프는 제공자 공개
//! 표준값이라 상수다. 흐름: `/auth/{p}`(state 발급→제공자 이동) → 콜백(state 검증→코드
//! 교환→프로필 조회) → ①연결된 회원이면 로그인 ②로그인 중이면 현재 계정에 연결
//! ③아니면 새 계정 생성(가입 유스케이스 재사용) 후 로그인.
//! **이메일로 기존 계정에 자동 연결하지 않는다** — 제공자 이메일 신뢰도가 제각각이라
//! 계정 탈취 벡터가 되기 때문(연결은 로그인 상태에서만).

use axum::extract::{Path, Query, State};
use axum::response::Redirect;
use serde::Deserialize;
use tower_sessions::Session;

use crate::application::login_member::LoginService;
use crate::application::register_member::{RegisterMemberService, RegisterRequest};
use crate::auth::current_user;
use crate::config::OauthProviderCfg;
use crate::error::Result;
use crate::infrastructure::member_repository::SeaOrmMemberRepository;
use crate::AppState;

/// 제공자 OAuth2 엔드포인트 메타(공개 표준값).
struct ProviderMeta {
    label: &'static str,
    authorize_url: &'static str,
    token_url: &'static str,
    userinfo_url: &'static str,
    scope: &'static str,
}

fn meta(provider: &str) -> Option<ProviderMeta> {
    Some(match provider {
        "kakao" => ProviderMeta {
            label: "카카오",
            authorize_url: "https://kauth.kakao.com/oauth/authorize",
            token_url: "https://kauth.kakao.com/oauth/token",
            userinfo_url: "https://kapi.kakao.com/v2/user/me",
            scope: "",
        },
        "naver" => ProviderMeta {
            label: "네이버",
            authorize_url: "https://nid.naver.com/oauth2.0/authorize",
            token_url: "https://nid.naver.com/oauth2.0/token",
            userinfo_url: "https://openapi.naver.com/v1/nid/me",
            scope: "",
        },
        "google" => ProviderMeta {
            label: "구글",
            authorize_url: "https://accounts.google.com/o/oauth2/v2/auth",
            token_url: "https://oauth2.googleapis.com/token",
            userinfo_url: "https://openidconnect.googleapis.com/v1/userinfo",
            scope: "openid email profile",
        },
        _ => return None,
    })
}

fn provider_cfg<'a>(state: &'a AppState, provider: &str) -> Option<&'a OauthProviderCfg> {
    state.config.oauth.iter().find(|c| c.provider == provider)
}

/// 로그인 화면에 노출할 활성 제공자 (id, 표시명) — login_form이 사용.
pub(crate) fn enabled_providers(state: &AppState) -> Vec<(String, &'static str)> {
    state
        .config
        .oauth
        .iter()
        .filter_map(|c| meta(&c.provider).map(|m| (c.provider.clone(), m.label)))
        .collect()
}

fn redirect_uri(state: &AppState, provider: &str) -> String {
    format!("{}/auth/{}/callback", state.config.site_url.trim_end_matches('/'), provider)
}

/// 인가 요청 URL 조립 (순수 — 단위 테스트 대상).
fn authorize_url(m: &ProviderMeta, client_id: &str, redirect: &str, state_token: &str) -> String {
    let mut url = format!(
        "{}?response_type=code&client_id={}&redirect_uri={}&state={}",
        m.authorize_url,
        urlencode(client_id),
        urlencode(redirect),
        urlencode(state_token),
    );
    if !m.scope.is_empty() {
        url.push_str(&format!("&scope={}", urlencode(m.scope)));
    }
    url
}

fn urlencode(s: &str) -> String {
    percent_encoding::utf8_percent_encode(s, percent_encoding::NON_ALPHANUMERIC).to_string()
}

/// 제공자 userinfo 응답에서 (고유 id, 닉네임, 이메일) 추출 (순수 — 단위 테스트 대상).
/// 닉네임/이메일은 제공자·동의 항목에 따라 없을 수 있다(빈 문자열).
fn parse_userinfo(provider: &str, v: &serde_json::Value) -> Option<(String, String, String)> {
    let s = |v: &serde_json::Value| v.as_str().unwrap_or("").to_string();
    match provider {
        "kakao" => {
            let uid = v.get("id")?.as_i64()?.to_string();
            let account = v.get("kakao_account").cloned().unwrap_or_default();
            let nickname = account
                .pointer("/profile/nickname")
                .map(s)
                .filter(|n| !n.is_empty())
                .or_else(|| v.pointer("/properties/nickname").map(s))
                .unwrap_or_default();
            let email = account.get("email").map(s).unwrap_or_default();
            Some((uid, nickname, email))
        }
        "naver" => {
            let r = v.get("response")?;
            let uid = s(r.get("id")?);
            if uid.is_empty() {
                return None;
            }
            Some((uid, r.get("nickname").map(s).unwrap_or_default(), r.get("email").map(s).unwrap_or_default()))
        }
        "google" => {
            let uid = s(v.get("sub")?);
            if uid.is_empty() {
                return None;
            }
            Some((uid, v.get("name").map(s).unwrap_or_default(), v.get("email").map(s).unwrap_or_default()))
        }
        _ => None,
    }
}

const SESSION_KEY: &str = "social_state";

/// GET /auth/{provider} — state 토큰을 세션에 심고 제공자 인가 화면으로.
pub async fn start(
    State(state): State<AppState>,
    session: Session,
    Path(provider): Path<String>,
) -> Result<Redirect> {
    let (Some(m), Some(cfg)) = (meta(&provider), provider_cfg(&state, &provider)) else {
        return Ok(Redirect::to("/login?error=social_unavailable"));
    };
    let state_token = uuid::Uuid::new_v4().simple().to_string();
    session.insert(SESSION_KEY, (provider.clone(), state_token.clone())).await?;
    Ok(Redirect::to(&authorize_url(&m, &cfg.client_id, &redirect_uri(&state, &provider), &state_token)))
}

#[derive(Deserialize)]
pub struct CallbackQuery {
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub error: String,
}

/// GET /auth/{provider}/callback — state 검증 → 코드 교환 → 프로필 → 로그인/연결/가입.
pub async fn callback(
    State(state): State<AppState>,
    session: Session,
    Path(provider): Path<String>,
    Query(q): Query<CallbackQuery>,
) -> Result<Redirect> {
    let fail = |key: &str| Redirect::to(&format!("/login?error={key}"));

    // CSRF 방어: 우리가 발급한 state와 제공자·값이 모두 일치해야 한다(1회용 — 즉시 제거).
    let stored: Option<(String, String)> = session.remove(SESSION_KEY).await?;
    let Some((sp, stok)) = stored else {
        return Ok(fail("social"));
    };
    if sp != provider || stok != q.state || q.code.is_empty() || !q.error.is_empty() {
        return Ok(fail("social"));
    }
    let (Some(m), Some(cfg)) = (meta(&provider), provider_cfg(&state, &provider)) else {
        return Ok(fail("social_unavailable"));
    };

    // 코드 → 액세스 토큰 (실패는 사용자 안내로 — 제공자 장애가 500이 되지 않게)
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .unwrap_or_default();
    let token_res: Option<serde_json::Value> = match client
        .post(m.token_url)
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", q.code.as_str()),
            ("client_id", cfg.client_id.as_str()),
            ("client_secret", cfg.client_secret.as_str()),
            ("redirect_uri", &redirect_uri(&state, &provider)),
            ("state", q.state.as_str()), // 네이버 필수, 타 제공자는 무시
        ])
        .send()
        .await
    {
        Ok(r) if r.status().is_success() => {
            r.text().await.ok().and_then(|b| serde_json::from_str(&b).ok())
        }
        _ => None,
    };
    let Some(access_token) = token_res
        .as_ref()
        .and_then(|v| v.get("access_token"))
        .and_then(|t| t.as_str())
        .map(str::to_string)
    else {
        tracing::warn!("[social] {provider} 토큰 교환 실패");
        return Ok(fail("social"));
    };

    // 프로필 조회 → (uid, 닉네임, 이메일)
    let info: Option<serde_json::Value> = match client
        .get(m.userinfo_url)
        .bearer_auth(&access_token)
        .send()
        .await
    {
        Ok(r) if r.status().is_success() => {
            r.text().await.ok().and_then(|b| serde_json::from_str(&b).ok())
        }
        _ => None,
    };
    let Some((uid, nickname, email)) = info.as_ref().and_then(|v| parse_userinfo(&provider, v))
    else {
        tracing::warn!("[social] {provider} 프로필 파싱 실패");
        return Ok(fail("social"));
    };

    // ① 이미 연결된 회원 → 소셜 로그인 (차단·휴면/탈퇴 복원은 도메인 규칙, D-087)
    let linked: Option<(i64,)> =
        sqlx::query_as("SELECT user_id FROM user_identities WHERE provider = $1 AND provider_uid = $2")
            .bind(&provider)
            .bind(&uid)
            .fetch_optional(&state.pool)
            .await?;
    if let Some((user_id,)) = linked {
        let service = LoginService::new(SeaOrmMemberRepository::new(state.db.clone()));
        return match service.authenticate_social(user_id, "").await? {
            Ok(grant) => {
                super::user::complete_login(&state, &session, grant.user_id).await?;
                Ok(Redirect::to("/"))
            }
            Err(_) => Ok(fail("blocked")),
        };
    }

    // ② 로그인 상태 → 현재 계정에 연결 (프로필에서 진입하는 흐름)
    if let Some(me) = current_user(&state.db, &session).await? {
        sqlx::query(
            "INSERT INTO user_identities (user_id, provider, provider_uid, email)
             VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
        )
        .bind(me.id)
        .bind(&provider)
        .bind(&uid)
        .bind(&email)
        .execute(&state.pool)
        .await?;
        return Ok(Redirect::to("/profile?msg=social_linked"));
    }

    // ③ 신규 가입 — 공개 가입과 같은 유스케이스(형식/중복 규칙 공유, D-036). 아이디는
    //    "{제공자}_{uid}" 기반 자동 생성, 닉네임 충돌은 접미사로 최대 5회 재시도.
    let base_username: String = format!(
        "{}_{}",
        provider,
        uid.chars().filter(|c| c.is_ascii_alphanumeric()).take(12).collect::<String>().to_lowercase()
    );
    let base_nickname = if nickname.trim().is_empty() {
        format!("{}회원", m.label)
    } else {
        nickname.trim().chars().take(20).collect::<String>()
    };
    let service = RegisterMemberService::new(SeaOrmMemberRepository::new(state.db.clone()));
    let mut created: Option<i64> = None;
    for attempt in 0..5u32 {
        let suffix = if attempt == 0 { String::new() } else { format!("{}", attempt + 1) };
        let password = uuid::Uuid::new_v4().simple().to_string(); // 로컬 로그인 불가(무작위)
        let request = RegisterRequest {
            username: format!("{base_username}{suffix}"),
            password: password.clone(),
            password2: password,
            nickname: format!("{base_nickname}{suffix}"),
            email: email.clone(),
            // 제공자가 본인 인증을 대신하므로 즉시 활성 (관리자 등록과 동일 취급)
            email_verified: true,
        };
        match service.register(request).await? {
            Ok(id) => {
                created = Some(id);
                break;
            }
            Err(crate::domain::member::RegError::Duplicate) => continue,
            Err(e) => {
                tracing::warn!("[social] {provider} 자동 가입 실패: {e:?}");
                return Ok(fail("social"));
            }
        }
    }
    let Some(user_id) = created else {
        return Ok(fail("social"));
    };
    sqlx::query(
        "INSERT INTO user_identities (user_id, provider, provider_uid, email) VALUES ($1, $2, $3, $4)",
    )
    .bind(user_id)
    .bind(&provider)
    .bind(&uid)
    .bind(&email)
    .execute(&state.pool)
    .await?;
    super::user::complete_login(&state, &session, user_id).await?;
    Ok(Redirect::to("/profile?msg=social_joined"))
}

/// 소셜 로그인 라우트 — `core_router()`가 merge한다 (라우트 분산).
pub fn routes() -> axum::Router<crate::AppState> {
    use axum::routing::get;
    axum::Router::new()
        .route("/auth/{provider}", get(start))
        .route("/auth/{provider}/callback", get(callback))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authorize_url_contains_client_redirect_state_scope() {
        let m = meta("google").unwrap();
        let url = authorize_url(&m, "cid-123", "https://ex.am/auth/google/callback", "st-9");
        assert!(url.starts_with("https://accounts.google.com/o/oauth2/v2/auth?response_type=code"));
        assert!(url.contains("client_id=cid%2D123") || url.contains("client_id=cid-123"));
        assert!(url.contains("redirect_uri=https%3A%2F%2Fex%2Eam%2Fauth%2Fgoogle%2Fcallback")
            || url.contains("redirect_uri=https%3A%2F%2Fex.am%2Fauth%2Fgoogle%2Fcallback"));
        assert!(url.contains("state=st%2D9") || url.contains("state=st-9"));
        assert!(url.contains("scope=openid%20email%20profile"));
        // 스코프 없는 제공자는 scope 파라미터 자체가 없다
        let k = meta("kakao").unwrap();
        assert!(!authorize_url(&k, "c", "r", "s").contains("scope="));
    }

    #[test]
    fn parses_kakao_userinfo() {
        let v = serde_json::json!({
            "id": 12345,
            "properties": {"nickname": "프로필닉"},
            "kakao_account": {"email": "a@b.c", "profile": {"nickname": "카카오닉"}}
        });
        let (uid, nick, email) = parse_userinfo("kakao", &v).unwrap();
        assert_eq!((uid.as_str(), nick.as_str(), email.as_str()), ("12345", "카카오닉", "a@b.c"));
        // 프로필 동의 없으면 properties 폴백, 이메일 없으면 빈 값
        let v2 = serde_json::json!({"id": 7, "properties": {"nickname": "속성닉"}});
        let (_, nick2, email2) = parse_userinfo("kakao", &v2).unwrap();
        assert_eq!((nick2.as_str(), email2.as_str()), ("속성닉", ""));
    }

    #[test]
    fn parses_naver_and_google_userinfo() {
        let n = serde_json::json!({"resultcode": "00", "response": {"id": "N-1", "nickname": "네이버닉", "email": "n@v.er"}});
        assert_eq!(parse_userinfo("naver", &n).unwrap().0, "N-1");
        let g = serde_json::json!({"sub": "G-1", "name": "구글이름", "email": "g@g.le"});
        let (uid, nick, email) = parse_userinfo("google", &g).unwrap();
        assert_eq!((uid.as_str(), nick.as_str(), email.as_str()), ("G-1", "구글이름", "g@g.le"));
        // 알 수 없는 제공자/uid 없음 → None
        assert!(parse_userinfo("github", &g).is_none());
        assert!(parse_userinfo("naver", &serde_json::json!({"response": {}})).is_none());
    }
}
