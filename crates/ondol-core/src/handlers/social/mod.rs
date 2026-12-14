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
        // 카카오가 **확인한** 이메일만 쓴다 (D-306) — 소셜 가입은 email_verified=true 로 만들어지고
        // 그 값이 OIDC userinfo 로 외부 앱에 신원으로 나간다. 확인 안 된 주소면 비워 둔다(가입은 된다).
        let verified = account.get("is_email_valid").and_then(|v| v.as_bool()) == Some(true)
            && account.get("is_email_verified").and_then(|v| v.as_bool()) == Some(true);
        let email = if verified { account.get("email").map(s).unwrap_or_default() } else { String::new() };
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
        // 구글이 확인한 이메일만 (D-306, 카카오와 같은 이유). OIDC userinfo 의 email_verified 는 불리언이다.
        let verified = v.get("email_verified").and_then(|b| b.as_bool()) == Some(true);
        Some((
            uid,
            v.get("name").map(s).unwrap_or_default(),
            if verified { v.get("email").map(s).unwrap_or_default() } else { String::new() },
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
mod confirm;
pub use confirm::*;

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
            "kakao_account": {"email": "a@b.c", "is_email_valid": true, "is_email_verified": true,
                              "profile": {"nickname": "카카오닉"}}
        });
        let (uid, nick, email) = Kakao.parse_userinfo(&v).unwrap();
        assert_eq!((uid.as_str(), nick.as_str(), email.as_str()), ("12345", "카카오닉", "a@b.c"));
        // 카카오가 확인하지 않은 이메일은 쓰지 않는다 (D-306) — 플래그가 없거나 false 면 빈 값.
        for acct in [
            serde_json::json!({"email": "a@b.c", "is_email_valid": true, "is_email_verified": false}),
            serde_json::json!({"email": "a@b.c", "is_email_valid": false, "is_email_verified": true}),
            serde_json::json!({"email": "a@b.c"}),
        ] {
            let v = serde_json::json!({"id": 1, "kakao_account": acct});
            assert_eq!(Kakao.parse_userinfo(&v).unwrap().2, "", "{acct}");
        }
        // 프로필 동의 없으면 properties 폴백, 이메일 없으면 빈 값
        let v2 = serde_json::json!({"id": 7, "properties": {"nickname": "속성닉"}});
        let (_, nick2, email2) = Kakao.parse_userinfo(&v2).unwrap();
        assert_eq!((nick2.as_str(), email2.as_str()), ("속성닉", ""));
    }

    #[test]
    fn parses_naver_and_google_userinfo() {
        let n = serde_json::json!({"resultcode": "00", "response": {"id": "N-1", "nickname": "네이버닉", "email": "n@v.er"}});
        assert_eq!(Naver.parse_userinfo(&n).unwrap().0, "N-1");
        let g = serde_json::json!({"sub": "G-1", "name": "구글이름", "email": "g@g.le", "email_verified": true});
        let (uid, nick, email) = Google.parse_userinfo(&g).unwrap();
        assert_eq!((uid.as_str(), nick.as_str(), email.as_str()), ("G-1", "구글이름", "g@g.le"));
        // 확인 안 된 구글 이메일은 쓰지 않는다 (D-306)
        let g2 = serde_json::json!({"sub": "G-2", "email": "g@g.le", "email_verified": false});
        assert_eq!(Google.parse_userinfo(&g2).unwrap().2, "");
        let g3 = serde_json::json!({"sub": "G-3", "email": "g@g.le"});
        assert_eq!(Google.parse_userinfo(&g3).unwrap().2, "");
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
