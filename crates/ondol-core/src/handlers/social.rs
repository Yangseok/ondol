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
use axum::response::{Redirect, Response};
use serde::Deserialize;
use tower_sessions::Session;

use crate::application::login_member::LoginService;
use crate::application::manage_member::MemberAccountRepository;
use crate::domain::member::LoginOutcome;
use crate::application::register_member::{RegisterMemberService, RegisterRequest};
use crate::auth::current_user;
use crate::config::OauthProviderCfg;
use crate::error::Result;
use crate::infrastructure::member_repository::SeaOrmMemberRepository;
use crate::AppState;

/// 제공자 OAuth2 엔드포인트 메타(공개 표준값).
/// 소셜 로그인 제공자 (D-164) — **파생 사이트의 확장점**.
///
/// 예전에는 `meta()`/`parse_userinfo()` 두 개의 `match` 팔이 전부였고, 제공자를 하나 더
/// 붙이려면 코어 파일을 고쳐야 했다(D-030 "코어 수정 금지"와 충돌). 메타데이터만으로는
/// 부족한 이유는 **userinfo 응답 형태가 제공자마다 다르기 때문**이다 — 카카오는
/// `kakao_account.profile.nickname`, 네이버는 `response.nickname`, 구글은 `name`.
/// 그래서 데이터가 아니라 트레이트다.
pub trait OauthProvider: Send + Sync {
    /// 제공자 id — 라우트(`/auth/{id}`)·`user_identities.provider`·설정 키에 쓰인다.
    fn id(&self) -> &'static str;
    /// 로그인 버튼 표시명 (브랜드 고유명사라 번역하지 않는다)
    fn label(&self) -> &'static str;
    fn authorize_url(&self) -> &'static str;
    fn token_url(&self) -> &'static str;
    fn userinfo_url(&self) -> &'static str;
    /// 권한 범위 — 빈 문자열이면 파라미터를 붙이지 않는다.
    fn scope(&self) -> &'static str {
        ""
    }
    /// userinfo 응답에서 (고유 id, 닉네임, 이메일) 추출.
    /// 닉네임·이메일은 동의 항목에 따라 없을 수 있다(빈 문자열). 고유 id 가 없으면 `None`.
    fn parse_userinfo(&self, v: &serde_json::Value) -> Option<(String, String, String)>;
}

/// 코어가 기본 제공하는 제공자 (D-164) — 파생 사이트는 `SiteHooks::oauth_providers()` 로 더한다.
pub fn core_providers() -> Vec<Box<dyn OauthProvider>> {
    vec![Box::new(Kakao), Box::new(Naver), Box::new(Google)]
}

pub struct Kakao;
impl OauthProvider for Kakao {
    fn id(&self) -> &'static str {
        "kakao"
    }
    fn label(&self) -> &'static str {
        "카카오" // i18n-ok: 브랜드 고유명사
    }
    fn authorize_url(&self) -> &'static str {
        "https://kauth.kakao.com/oauth/authorize"
    }
    fn token_url(&self) -> &'static str {
        "https://kauth.kakao.com/oauth/token"
    }
    fn userinfo_url(&self) -> &'static str {
        "https://kapi.kakao.com/v2/user/me"
    }
    fn parse_userinfo(&self, v: &serde_json::Value) -> Option<(String, String, String)> {
        let s = |v: &serde_json::Value| v.as_str().unwrap_or("").to_string();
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
}

pub struct Naver;
impl OauthProvider for Naver {
    fn id(&self) -> &'static str {
        "naver"
    }
    fn label(&self) -> &'static str {
        "네이버" // i18n-ok: 브랜드 고유명사
    }
    fn authorize_url(&self) -> &'static str {
        "https://nid.naver.com/oauth2.0/authorize"
    }
    fn token_url(&self) -> &'static str {
        "https://nid.naver.com/oauth2.0/token"
    }
    fn userinfo_url(&self) -> &'static str {
        "https://openapi.naver.com/v1/nid/me"
    }
    fn parse_userinfo(&self, v: &serde_json::Value) -> Option<(String, String, String)> {
        let s = |v: &serde_json::Value| v.as_str().unwrap_or("").to_string();
        let r = v.get("response")?;
        let uid = s(r.get("id")?);
        if uid.is_empty() {
            return None;
        }
        Some((
            uid,
            r.get("nickname").map(s).unwrap_or_default(),
            r.get("email").map(s).unwrap_or_default(),
        ))
    }
}

pub struct Google;
impl OauthProvider for Google {
    fn id(&self) -> &'static str {
        "google"
    }
    fn label(&self) -> &'static str {
        "구글" // i18n-ok: 브랜드 고유명사
    }
    fn authorize_url(&self) -> &'static str {
        "https://accounts.google.com/o/oauth2/v2/auth"
    }
    fn token_url(&self) -> &'static str {
        "https://oauth2.googleapis.com/token"
    }
    fn userinfo_url(&self) -> &'static str {
        "https://openidconnect.googleapis.com/v1/userinfo"
    }
    fn scope(&self) -> &'static str {
        "openid email profile"
    }
    fn parse_userinfo(&self, v: &serde_json::Value) -> Option<(String, String, String)> {
        let s = |v: &serde_json::Value| v.as_str().unwrap_or("").to_string();
        let uid = s(v.get("sub")?);
        if uid.is_empty() {
            return None;
        }
        Some((
            uid,
            v.get("name").map(s).unwrap_or_default(),
            v.get("email").map(s).unwrap_or_default(),
        ))
    }
}

/// 주입된 레지스트리에서 제공자를 찾는다 (D-164).
fn provider_of<'a>(state: &'a AppState, id: &str) -> Option<&'a dyn OauthProvider> {
    state.oauth_providers.iter().find(|p| p.id() == id).map(|b| &**b)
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
        .filter_map(|c| provider_of(state, &c.provider).map(|m| (c.provider.clone(), m.label())))
        .collect()
}

fn redirect_uri(state: &AppState, provider: &str) -> String {
    format!("{}/auth/{}/callback", state.config.site_url.trim_end_matches('/'), provider)
}

/// 인가 요청 URL 조립 (순수 — 단위 테스트 대상).
fn authorize_url(m: &dyn OauthProvider, client_id: &str, redirect: &str, state_token: &str) -> String {
    let mut url = format!(
        "{}?response_type=code&client_id={}&redirect_uri={}&state={}",
        m.authorize_url(),
        urlencode(client_id),
        urlencode(redirect),
        urlencode(state_token),
    );
    if !m.scope().is_empty() {
        url.push_str(&format!("&scope={}", urlencode(m.scope())));
    }
    url
}

fn urlencode(s: &str) -> String {
    percent_encoding::utf8_percent_encode(s, percent_encoding::NON_ALPHANUMERIC).to_string()
}

/// 콜백 처리 방침 (순수) — 로그인 상태와 기존 연결 여부로 결정.
/// 핵심 규칙: **로그인 중이면 세션을 절대 바꾸지 않는다**(연결 의도로 해석) — 다른 계정에
/// 연결된 소셜로 조용히 갈아타지는 사고 방지 (D-088 후속).
#[derive(Debug, PartialEq, Eq)]
enum CallbackAction {
    /// 로그인 중 + 이미 내 계정에 연결됨 → 안내만
    AlreadyMine,
    /// 로그인 중 + 다른 계정에 연결됨 → 세션 유지, 병합 안내
    TakenByOther,
    /// 로그인 중 + 미연결 → 내 계정에 연결
    LinkToMe,
    /// 비로그인 + 연결된 계정 있음 → 그 계정으로 로그인
    LoginLinked(i64),
    /// 비로그인 + 미연결 → 가입 확인 화면
    Signup,
}

fn callback_action(me: Option<i64>, linked: Option<i64>) -> CallbackAction {
    match (me, linked) {
        (Some(m), Some(l)) if m == l => CallbackAction::AlreadyMine,
        (Some(_), Some(_)) => CallbackAction::TakenByOther,
        (Some(_), None) => CallbackAction::LinkToMe,
        (None, Some(l)) => CallbackAction::LoginLinked(l),
        (None, None) => CallbackAction::Signup,
    }
}

/// 소셜 연결 생성(멱등) — 콜백 연결·확인 가입·link-on-login이 공유하는 단일 경로.
async fn link_identity(
    state: &AppState,
    user_id: i64,
    provider: &str,
    uid: &str,
    email: &str,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO user_identities (user_id, provider, provider_uid, email)
         VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
    )
    .bind(user_id)
    .bind(provider)
    .bind(uid)
    .bind(email)
    .execute(&state.pool)
    .await?;
    Ok(())
}

/// 제공자 id → 표시명 (프로필 연결 목록 등 화면용). 미지원 id는 None.
pub(crate) fn provider_label(state: &AppState, provider: &str) -> Option<&'static str> {
    provider_of(state, provider).map(|m| m.label())
}

const SESSION_KEY: &str = "social_state";
/// 콜백에서 받은 제공자 프로필(제공자, uid, 닉네임, 이메일) — 가입 확인 화면까지 세션에 보관.
const PENDING_KEY: &str = "social_pending";

/// GET /auth/{provider} — state 토큰을 세션에 심고 제공자 인가 화면으로.
pub async fn start(
    State(state): State<AppState>,
    session: Session,
    Path(provider): Path<String>,
    Query(q): Query<StartQuery>,
) -> Result<Redirect> {
    let (Some(m), Some(cfg)) = (provider_of(&state, &provider), provider_cfg(&state, &provider)) else {
        return Ok(Redirect::to("/login?error=social_unavailable"));
    };
    let state_token = uuid::Uuid::new_v4().simple().to_string();
    // `purpose` (D-175): 평소는 로그인/연결, `?purpose=reauth` 면 **재인증**이다 — 탈퇴처럼
    // 되돌릴 수 없는 행위 직전에 "정말 본인인가"를 제공자에게 다시 묻는 왕복.
    let purpose = if q.purpose == "reauth" { "reauth" } else { "" }.to_string();
    session
        .insert(SESSION_KEY, (provider.clone(), state_token.clone(), purpose))
        .await?;
    Ok(Redirect::to(&authorize_url(m, &cfg.client_id, &redirect_uri(&state, &provider), &state_token)))
}

#[derive(Deserialize, Default)]
pub struct StartQuery {
    #[serde(default)]
    pub purpose: String,
}

/// 재인증 성공 표식 — `(user_id, provider, provider_uid, unix_secs)`. 세션에 담기고 **1회용**이다.
pub(crate) const REAUTH_KEY: &str = "social_reauth_ok";

/// 표식 유효 기간 — 짧게 둔다. 한 번의 확인으로 오래 여러 일을 하게 두면 의미가 옅어진다.
const REAUTH_VALID_SECS: i64 = 600;

/// 표식을 **소비**하고, 지금 이 순간의 서버 상태로 유효한지 판정한다 (D-175/D-176).
///
/// 세 겹이다:
/// 1. **1회용** — 성공이든 실패든 먼저 지운다. 한 번의 재인증으로 되돌릴 수 없는 행위를
///    여러 번 하게 두지 않는다.
/// 2. **연결 재검증** — 표식을 발급한 **그 연결 자체**(제공자 + 계정 식별자)가 아직 살아 있는지
///    DB로 확인한다. 열쇠를 느슨하게 잡으면 구멍이 한 겹씩 남는다:
///    "아무 소셜이든" → 카카오 표식이 구글 연결로 통과 / "그 제공자면" → 카카오 A 표식이
///    A 를 끊고 붙인 **카카오 B** 로 통과. 그래서 `(user_id, provider, provider_uid)` 로 찾는다.
/// 3. **자격 변경 무효화** — 발급 이후 비밀번호가 바뀌었으면 낡은 증거다. 세션 밖(다른 기기)의
///    변경도 여기서 잡힌다 — 판정 근거를 세션이 아니라 **DB 상태**에 두었기 때문이다.
pub(crate) async fn take_reauth(
    state: &AppState,
    session: &Session,
    user_id: i64,
) -> Result<bool> {
    // 먼저 소비한다 — 실패해도 태워야 재시도로 표식을 재사용할 수 없다.
    // 모양이 다른 옛 표식(세션에 남은 이전 배포의 값)은 **없는 것으로 본다** — 해석 실패를
    // 오류로 올리면 세션 하나가 프로필 화면을 통째로 500 으로 만든다.
    let Some((uid, provider, provider_uid, issued_at)) = session
        .remove::<(i64, String, String, i64)>(REAUTH_KEY)
        .await
        .unwrap_or(None)
    else {
        // 모양이 어긋난 값이 남아 있을 수 있으니 키 자체를 비운다.
        let _ = session.remove::<serde_json::Value>(REAUTH_KEY).await;
        return Ok(false);
    };

    // 서버 상태 조회는 영속 계층에(테스트가 붙는 자리), 판정은 도메인에.
    let st = MemberAccountRepository::reauth_state(
        &SeaOrmMemberRepository::new(state.db.clone()),
        uid,
        &provider,
        &provider_uid,
    )
    .await?;

    let ticket = crate::domain::member::ReauthTicket {
        user_id: uid,
        provider,
        provider_uid,
        issued_at,
    };
    let cx = crate::domain::member::ReauthContext {
        now: chrono::Utc::now().timestamp(),
        max_age_secs: REAUTH_VALID_SECS,
        identity_still_linked: st.identity_still_linked,
        password_changed_at: st.password_changed_at,
    };
    Ok(crate::domain::member::reauth_ticket_valid(&ticket, user_id, &cx))
}

/// 이 세션의 재인증 표식을 즉시 버린다 (D-176) — 자격이 바뀌는 행위가 부른다.
///
/// DB 상태 재검증([`take_reauth`])이 이미 같은 사건을 잡지만, **같은 세션에서 벌어진 변경은
/// 그 자리에서 지우는 편이 정직하다** — 화면이 "본인 확인됨"을 계속 보여주다가 제출 순간
/// 거부되는 것보다, 바뀐 즉시 다시 확인하라고 하는 쪽이 낫다.
pub(crate) async fn drop_reauth(session: &Session) -> Result<()> {
    // 값의 모양과 무관하게 지운다 — 표식의 형태가 바뀌어도 무효화는 계속 동작해야 한다.
    let _: Option<serde_json::Value> = session.remove(REAUTH_KEY).await?;
    Ok(())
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
    let stored: Option<(String, String, String)> = session.remove(SESSION_KEY).await?;
    let Some((sp, stok, purpose)) = stored else {
        return Ok(fail("social"));
    };
    if sp != provider || stok != q.state || q.code.is_empty() || !q.error.is_empty() {
        return Ok(fail("social"));
    }
    let (Some(m), Some(cfg)) = (provider_of(&state, &provider), provider_cfg(&state, &provider)) else {
        return Ok(fail("social_unavailable"));
    };

    // 코드 → 액세스 토큰 (실패는 사용자 안내로 — 제공자 장애가 500이 되지 않게)
    // 공유 클라이언트(D-090) — 커넥션 재사용, 타임아웃은 요청별 10초.
    let client = &state.http;
    let token_res: Option<serde_json::Value> = match client
        .post(m.token_url())
        .timeout(std::time::Duration::from_secs(10))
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
        .get(m.userinfo_url())
        .timeout(std::time::Duration::from_secs(10))
        .bearer_auth(&access_token)
        .send()
        .await
    {
        Ok(r) if r.status().is_success() => {
            r.text().await.ok().and_then(|b| serde_json::from_str(&b).ok())
        }
        _ => None,
    };
    let Some((uid, nickname, email)) = info.as_ref().and_then(|v| m.parse_userinfo(v))
    else {
        tracing::warn!("[social] {provider} 프로필 파싱 실패");
        return Ok(fail("social"));
    };

    // 로그인 상태·연결 여부로 방침 결정 (순수 함수 — 단위 테스트) — 로그인 중이면 세션 불변.
    let linked: Option<(i64,)> =
        sqlx::query_as("SELECT user_id FROM user_identities WHERE provider = $1 AND provider_uid = $2")
            .bind(&provider)
            .bind(&uid)
            .fetch_optional(&state.pool)
            .await?;
    let me = current_user(&state.db, &session).await?;
    match callback_action(me.as_ref().map(|u| u.id), linked.map(|(id,)| id)) {
        // `AlreadyMine` = 로그인한 사람이 **이 identity 의 주인**이다 — 재인증이 확인하려던 것이
        // 정확히 이것이다 (D-175). 소유 확인 없이 표식을 심으면 아무 소셜 계정으로 로그인해
        // 남의 계정을 지울 수 있다.
        CallbackAction::AlreadyMine if purpose == "reauth" => {
            let me_id = me.expect("AlreadyMine 은 로그인 상태에서만").id;
            // `uid` 는 이 콜백이 방금 제공자에게서 받은 **계정 식별자**(OAuth subject)다.
            // 그 값을 표식에 함께 담아야 "발급한 그 연결"에 묶인다 (D-177).
            session
                .insert(
                    REAUTH_KEY,
                    (me_id, provider.clone(), uid.clone(), chrono::Utc::now().timestamp()),
                )
                .await?;
            Ok(Redirect::to("/profile?reauth=ok#withdraw"))
        }
        CallbackAction::AlreadyMine => Ok(Redirect::to("/profile?msg=social_already")),
        CallbackAction::TakenByOther => Ok(Redirect::to("/profile?error=social_taken")),
        CallbackAction::LinkToMe => {
            let me = me.expect("LinkToMe는 로그인 상태에서만");
            link_identity(&state, me.id, &provider, &uid, &email).await?;
            Ok(Redirect::to("/profile?msg=social_linked"))
        }
        CallbackAction::LoginLinked(user_id) => {
            // 차단·휴면/탈퇴 복원은 도메인 규칙 (D-087)
            let service = LoginService::new(SeaOrmMemberRepository::new(state.db.clone()));
            match service.authenticate_social(user_id, "").await? {
                Ok(LoginOutcome::Granted(grant)) => {
                    super::user::complete_login(&state, &session, grant.user_id).await?;
                    Ok(Redirect::to("/"))
                }
                // 소셜도 일반 로그인과 같은 답을 낸다 (D-175) — 갈라놓으면 "웹은 묻고 소셜은
                // 안 묻는" 정책 분열이 생긴다.
                Ok(LoginOutcome::WithdrawalPending { user_id }) => {
                    session.insert(super::user::RESTORE_PENDING_KEY, user_id).await?;
                    Ok(Redirect::to("/account/restore"))
                }
                Err(_) => Ok(fail("blocked")),
            }
        }
        CallbackAction::Signup => {
            // 바로 계정을 만들지 않고 **가입 확인 화면**으로 (D-087 개선안 #1).
            // 프로필은 세션에 보관(인가 코드는 1회용이라 재교환 불가) — 확인 POST에서 사용.
            session
                .insert(PENDING_KEY, (provider.clone(), uid, nickname, email))
                .await?;
            Ok(Redirect::to("/auth/confirm"))
        }
    }
}

/// 아이디 마스킹 — 확인 화면에서 기존 계정 존재를 알리되 노출은 최소화(앞 2자 + ***).
fn mask_username(u: &str) -> String {
    let head: String = u.chars().take(2).collect();
    format!("{head}***")
}

/// GET /auth/confirm — 새 계정 생성 확인 화면 (D-087 개선안 #1·#2).
/// 같은 이메일의 기존 계정이 있으면 "그 계정으로 로그인 후 연결"을 안내한다(자동 병합은 금지).
#[derive(Deserialize)]
pub struct ConfirmParams {
    #[serde(default)]
    pub error: Option<String>,
}

pub async fn confirm_page(
    State(state): State<AppState>,
    session: Session,
    Query(params): Query<ConfirmParams>,
) -> Result<Response> {
    use axum::response::IntoResponse;
    let Some((provider, _uid, nickname, email)) =
        session.get::<(String, String, String, String)>(PENDING_KEY).await?
    else {
        return Ok(Redirect::to("/login?error=social").into_response());
    };
    let Some(m) = provider_of(&state, &provider) else {
        return Ok(Redirect::to("/login?error=social").into_response());
    };
    // 이메일이 같은 기존 계정 안내 (#2) — 로그인시켜 주지는 않는다(계정 탈취 벡터 차단)
    let existing_masked: Option<String> = if email.trim().is_empty() {
        None
    } else {
        sqlx::query_scalar::<_, String>("SELECT username FROM users WHERE email = $1 AND email <> '' LIMIT 1")
            .bind(email.trim())
            .fetch_optional(&state.pool)
            .await?
            .map(|u| mask_username(&u))
    };
    let user = current_user(&state.db, &session).await?;
    let mut ctx = crate::handlers::page_context(&state, &session, &user).await?;
    ctx.insert("provider_label", m.label());
    ctx.insert("provider", &provider); // 템플릿이 t("social." ~ provider)로 표시명을 번역 (D-093)
    ctx.insert("social_nickname", &nickname);
    ctx.insert("social_email", &email);
    ctx.insert("existing_masked", &existing_masked);
    // 연결 시도 실패 안내 (link-on-login, D-088)
    let link_error_key = match params.error.as_deref() {
        Some("cred") => "auth.err.bad_credentials",
        Some("locked") => "auth.err.throttled",
        _ => "",
    };
    if !link_error_key.is_empty() {
        let ui = crate::handlers::ui_lang(&state, &session).await;
        ctx.insert("link_error", &crate::i18n::translate(&ui, link_error_key));
    }
    Ok(crate::handlers::render(&state, "social_confirm.html", &ctx)?.into_response())
}

/// POST /auth/confirm — 확인 후 실제 계정 생성 + 로그인.
/// 가입은 공개 가입과 같은 유스케이스(형식/중복/포인트/그룹 규칙 공유), 닉네임 충돌은 접미사.
pub async fn confirm_create(State(state): State<AppState>, session: Session) -> Result<Redirect> {
    let Some((provider, uid, nickname, email)) =
        session.remove::<(String, String, String, String)>(PENDING_KEY).await?
    else {
        return Ok(Redirect::to("/login?error=social"));
    };
    let Some(m) = provider_of(&state, &provider) else {
        return Ok(Redirect::to("/login?error=social"));
    };
    let Some(user_id) = create_social_account(&state, &provider, &uid, &nickname, &email, m.label())
        .await?
    else {
        return Ok(Redirect::to("/login?error=social"));
    };
    super::user::complete_login(&state, &session, user_id).await?;
    Ok(Redirect::to("/profile?msg=social_joined"))
}

/// 소셜 프로필로 계정을 만든다 — **웹 확인 화면과 앱 네이티브 경로가 공유한다**.
///
/// 공유하는 이유가 D-175 그 자체다: 이 함수가 하는 세 가지(`password_set_at = NULL`,
/// `signup_provider` 기록, `link_identity`)를 한 곳이라도 빠뜨리면 그 계정은 **탈퇴조차 할 수
/// 없게 된다**. 경로마다 다시 쓰면 언젠가 하나가 빠진다.
///
/// 가입 자체는 공개 가입과 **같은 유스케이스**를 쓴다(형식·중복·포인트·그룹 규칙 공유).
/// 닉네임/아이디 충돌은 접미사로 최대 5회 재시도한다.
pub(crate) async fn create_social_account(
    state: &AppState,
    provider: &str,
    uid: &str,
    nickname: &str,
    email: &str,
    provider_label: &str,
) -> Result<Option<i64>> {
    let base_username: String = format!(
        "{}_{}",
        provider,
        uid.chars().filter(|c| c.is_ascii_alphanumeric()).take(12).collect::<String>().to_lowercase()
    );
    let base_nickname = if nickname.trim().is_empty() {
        format!("{provider_label}회원")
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
            email: email.to_string(),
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
                return Ok(None);
            }
        }
    }
    let Some(user_id) = created else {
        return Ok(None);
    };
    // 이 계정에는 **로컬 비밀번호가 없다** (D-175). 가입 유스케이스는 공개 가입과 공유하므로
    // 무작위 비밀번호가 들어가 있는데, 그 해시를 "비밀번호를 가졌다"로 읽으면 이 회원은
    // 알 수 없는 값을 요구받아 탈퇴조차 못 하게 된다 — 만든 쪽이 사실대로 표시한다.
    //
    // 가입 제공자도 여기서 남긴다 (D-172): `user_identities` 로 짐작할 수는 있지만, 나중에
    // 제공자를 더 연결하면 **최초 경로를 구분할 수 없게 된다**. 만든 쪽이 사실을 기록한다.
    sqlx::query(
        "UPDATE users SET password_set_at = NULL, signup_provider = $2 WHERE id = $1",
    )
    .bind(user_id)
    .bind(provider)
    .execute(&state.pool)
    .await?;
    link_identity(state, user_id, provider, uid, email).await?;
    Ok(Some(user_id))
}

#[derive(Deserialize)]
pub struct LinkForm {
    pub username: String,
    pub password: String,
}

/// POST /auth/confirm/link — link-on-login (D-088, XenForo "Associate Existing Account" 대응).
/// 확인 화면에서 기존 계정 자격을 그 자리에서 검증해, 새 계정을 만들지 않고 소셜을 연결한다.
/// 인증은 일반 로그인과 같은 유스케이스(차단/이메일 인증/휴면 복원)와 무차별 대입 잠금을 지난다.
pub async fn confirm_link(
    State(state): State<AppState>,
    session: Session,
    axum::extract::ConnectInfo(addr): axum::extract::ConnectInfo<std::net::SocketAddr>,
    headers: axum::http::HeaderMap,
    axum::Form(form): axum::Form<LinkForm>,
) -> Result<Redirect> {
    // 대기 중인 소셜 프로필이 없으면 이 폼에 올 수 없다(직접 POST 방지)
    let Some((provider, uid, _nickname, email)) =
        session.get::<(String, String, String, String)>(PENDING_KEY).await?
    else {
        return Ok(Redirect::to("/login?error=social"));
    };

    let ip = crate::security::client_ip(&state.config, addr.ip(), &headers).to_string();
    let throttle_key = format!("{}|{}", ip, form.username.trim().to_lowercase());
    if state.login_throttle.is_locked(&throttle_key).await {
        return Ok(Redirect::to("/auth/confirm?error=locked"));
    }
    let service = LoginService::new(SeaOrmMemberRepository::new(state.db.clone()));
    match service.authenticate(form.username.trim(), &form.password, &ip).await? {
        Ok(LoginOutcome::Granted(grant)) => {
            state.login_throttle.reset(&throttle_key).await;
            link_identity(&state, grant.user_id, &provider, &uid, &email).await?;
            let _: Option<(String, String, String, String)> = session.remove(PENDING_KEY).await?;
            super::user::complete_login(&state, &session, grant.user_id).await?;
            Ok(Redirect::to("/profile?msg=social_linked"))
        }
        // 탈퇴 유예 중인 계정에 소셜을 새로 붙이지 않는다 — 먼저 계정을 되살릴지 정해야 한다.
        Ok(LoginOutcome::WithdrawalPending { user_id }) => {
            state.login_throttle.reset(&throttle_key).await;
            let _: Option<(String, String, String, String)> = session.remove(PENDING_KEY).await?;
            session.insert(super::user::RESTORE_PENDING_KEY, user_id).await?;
            Ok(Redirect::to("/account/restore"))
        }
        Err(_) => {
            state.login_throttle.note_failure(&throttle_key).await;
            Ok(Redirect::to("/auth/confirm?error=cred"))
        }
    }
}

/// POST /auth/{provider}/unlink — 소셜 연결 해제 (D-087 개선안 #3).
/// 마지막 로그인 수단이면서 이메일도 없으면(복구 불가) 해제를 거부한다.
pub async fn unlink(
    State(state): State<AppState>,
    session: Session,
    crate::handlers::guard::Member(u): crate::handlers::guard::Member,
    Path(provider): Path<String>,
) -> Result<Redirect> {
    let (total,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM user_identities WHERE user_id = $1")
            .bind(u.id)
            .fetch_one(&state.pool)
            .await?;
    let (email,): (String,) = sqlx::query_as("SELECT email FROM users WHERE id = $1")
        .bind(u.id)
        .fetch_one(&state.pool)
        .await?;
    if total <= 1 && email.trim().is_empty() {
        // 비밀번호를 모를 수 있는 소셜 계정 + 이메일 없음 → 해제하면 계정 복구 수단이 없다
        return Ok(Redirect::to("/profile?error=social_last"));
    }
    sqlx::query("DELETE FROM user_identities WHERE user_id = $1 AND provider = $2")
        .bind(u.id)
        .bind(&provider)
        .execute(&state.pool)
        .await?;
    // 연결을 끊었으면 그 제공자로 받아 둔 재인증도 근거를 잃는다 (D-176).
    drop_reauth(&session).await?;
    Ok(Redirect::to("/profile?msg=social_unlinked"))
}

/// 소셜 로그인 라우트 — `core_router()`가 merge한다 (라우트 분산).
pub fn routes() -> axum::Router<crate::AppState> {
    use axum::routing::get;
    use axum::routing::post;
    axum::Router::new()
        .route("/auth/confirm", get(confirm_page).post(post_confirm_alias))
        .route("/auth/confirm/link", post(confirm_link))
        .route("/auth/{provider}", get(start))
        .route("/auth/{provider}/callback", get(callback))
        .route("/auth/{provider}/unlink", post(unlink))
}

/// POST /auth/confirm 별칭 — get(...).post(...) 체인용.
async fn post_confirm_alias(state: State<AppState>, session: Session) -> Result<Redirect> {
    confirm_create(state, session).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authorize_url_contains_client_redirect_state_scope() {
        let url = authorize_url(&Google, "cid-123", "https://ex.am/auth/google/callback", "st-9");
        assert!(url.starts_with("https://accounts.google.com/o/oauth2/v2/auth?response_type=code"));
        assert!(url.contains("client_id=cid%2D123") || url.contains("client_id=cid-123"));
        assert!(url.contains("redirect_uri=https%3A%2F%2Fex%2Eam%2Fauth%2Fgoogle%2Fcallback")
            || url.contains("redirect_uri=https%3A%2F%2Fex.am%2Fauth%2Fgoogle%2Fcallback"));
        assert!(url.contains("state=st%2D9") || url.contains("state=st-9"));
        assert!(url.contains("scope=openid%20email%20profile"));
        // 스코프 없는 제공자는 scope 파라미터 자체가 없다
        assert!(!authorize_url(&Kakao, "c", "r", "s").contains("scope="));
    }

    #[test]
    fn callback_action_never_switches_logged_in_session() {
        use CallbackAction::*;
        assert_eq!(callback_action(Some(1), Some(1)), AlreadyMine);
        assert_eq!(callback_action(Some(1), Some(2)), TakenByOther, "다른 계정 소셜로 세션 전환 금지");
        assert_eq!(callback_action(Some(1), None), LinkToMe);
        assert_eq!(callback_action(None, Some(2)), LoginLinked(2));
        assert_eq!(callback_action(None, None), Signup);
    }

    #[test]
    fn masks_username_for_hint() {
        assert_eq!(mask_username("kakao_1234"), "ka***");
        assert_eq!(mask_username("ab"), "ab***");
        assert_eq!(mask_username("한글아이디"), "한글***");
    }

    #[test]
    fn parses_kakao_userinfo() {
        let v = serde_json::json!({
            "id": 12345,
            "properties": {"nickname": "프로필닉"},
            "kakao_account": {"email": "a@b.c", "profile": {"nickname": "카카오닉"}}
        });
        let (uid, nick, email) = Kakao.parse_userinfo(&v).unwrap();
        assert_eq!((uid.as_str(), nick.as_str(), email.as_str()), ("12345", "카카오닉", "a@b.c"));
        // 프로필 동의 없으면 properties 폴백, 이메일 없으면 빈 값
        let v2 = serde_json::json!({"id": 7, "properties": {"nickname": "속성닉"}});
        let (_, nick2, email2) = Kakao.parse_userinfo(&v2).unwrap();
        assert_eq!((nick2.as_str(), email2.as_str()), ("속성닉", ""));
    }

    #[test]
    fn parses_naver_and_google_userinfo() {
        let n = serde_json::json!({"resultcode": "00", "response": {"id": "N-1", "nickname": "네이버닉", "email": "n@v.er"}});
        assert_eq!(Naver.parse_userinfo(&n).unwrap().0, "N-1");
        let g = serde_json::json!({"sub": "G-1", "name": "구글이름", "email": "g@g.le"});
        let (uid, nick, email) = Google.parse_userinfo(&g).unwrap();
        assert_eq!((uid.as_str(), nick.as_str(), email.as_str()), ("G-1", "구글이름", "g@g.le"));
        // uid 없음 → None
        assert!(Naver.parse_userinfo(&serde_json::json!({"response": {}})).is_none());
    }

    /// 코어 제공자 목록이 곧 확장의 기준선이다 (D-164) — 사이트가 같은 id 를 주면 덮어쓴다.
    #[test]
    fn core_providers_are_the_three_known_ones() {
        let ids: Vec<&str> = core_providers().iter().map(|p| p.id()).collect();
        assert_eq!(ids, ["kakao", "naver", "google"]);
        // 트레이트로 뽑았으므로 파생 사이트가 같은 형태로 하나 더 만들 수 있다.
        assert!(core_providers().iter().all(|p| !p.authorize_url().is_empty()));
    }
}
