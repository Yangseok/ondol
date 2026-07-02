//! 비밀번호 해시(bcrypt)를 async 런타임 밖에서 수행 (성능).
//!
//! bcrypt(DEFAULT_COST=12)는 CPU를 ~250ms 점유하는 **동기 CPU 작업**이라, async 워커
//! 스레드에서 직접 돌리면 그동안 그 스레드가 다른 요청을 처리하지 못한다(이벤트 루프 굶김).
//! `spawn_blocking`으로 전용 블로킹 스레드 풀에 격리해, 인증 스파이크에도 읽기 응답성을 보존한다.
//! (해시 자체가 빨라지는 건 아니고, async 워커를 막지 않게 옮기는 것.)

/// 비밀번호를 bcrypt(DEFAULT_COST)로 해시. 블로킹 풀에서 수행.
pub async fn hash(password: &str) -> anyhow::Result<String> {
    let pw = password.to_string();
    tokio::task::spawn_blocking(move || bcrypt::hash(&pw, bcrypt::DEFAULT_COST))
        .await
        .map_err(|e| anyhow::anyhow!("bcrypt hash 작업 실패: {e}"))?
        .map_err(|e| anyhow::anyhow!("bcrypt hash: {e}"))
}

/// 비밀번호와 해시 일치 여부. 해시 파싱 오류는 false. 블로킹 풀에서 수행.
pub async fn verify(password: &str, hash: &str) -> bool {
    let (pw, h) = (password.to_string(), hash.to_string());
    tokio::task::spawn_blocking(move || bcrypt::verify(&pw, &h).unwrap_or(false))
        .await
        .unwrap_or(false)
}
