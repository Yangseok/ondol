//! 민감정보(AI API 키 등) 대칭 암호화 — DB at-rest 보호 (D-071).
//!
//! 키는 `.env`의 `APP_SECRET`에서 SHA-256으로 파생(Rails secret_key_base / Django SECRET_KEY 방식).
//! 알고리즘은 AES-256-GCM(인증 암호화) — 저장 형식은 `base64(nonce(12B) || ciphertext)`.
//! `APP_SECRET`이 비어 있으면 암호화 비활성(로컬 모델은 키가 없어 무관) — 호출부가 판단한다.

use aes_gcm::aead::Aead;
use aes_gcm::{Aes256Gcm, Key, KeyInit, Nonce};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use rand::RngCore;
use sha2::{Digest, Sha256};

/// APP_SECRET → 32바이트 AES 키 파생.
fn cipher_from(secret: &str) -> anyhow::Result<Aes256Gcm> {
    if secret.trim().is_empty() {
        anyhow::bail!("APP_SECRET 미설정 — 키 암호화를 사용할 수 없습니다(.env에 APP_SECRET 설정 필요)");
    }
    let mut hasher = Sha256::new();
    hasher.update(secret.as_bytes());
    let key_bytes = hasher.finalize(); // 32B
    let key = Key::<Aes256Gcm>::from_slice(&key_bytes);
    Ok(Aes256Gcm::new(key))
}

/// 평문을 `secret`으로 암호화 → base64 문자열. 빈 평문은 빈 문자열 그대로(저장 단순화).
pub fn encrypt(secret: &str, plaintext: &str) -> anyhow::Result<String> {
    if plaintext.is_empty() {
        return Ok(String::new());
    }
    let cipher = cipher_from(secret)?;
    let mut nonce_bytes = [0u8; 12];
    rand::rngs::OsRng.fill_bytes(&mut nonce_bytes);
    let nonce = Nonce::from_slice(&nonce_bytes);
    let ct = cipher
        .encrypt(nonce, plaintext.as_bytes())
        .map_err(|e| anyhow::anyhow!("암호화 실패: {e}"))?;
    let mut blob = Vec::with_capacity(12 + ct.len());
    blob.extend_from_slice(&nonce_bytes);
    blob.extend_from_slice(&ct);
    Ok(STANDARD.encode(blob))
}

/// base64 암호문을 `secret`으로 복호화 → 평문. 빈 입력은 빈 문자열.
pub fn decrypt(secret: &str, blob_b64: &str) -> anyhow::Result<String> {
    if blob_b64.is_empty() {
        return Ok(String::new());
    }
    let cipher = cipher_from(secret)?;
    let blob = STANDARD.decode(blob_b64).map_err(|e| anyhow::anyhow!("base64 디코드 실패: {e}"))?;
    if blob.len() < 12 {
        anyhow::bail!("암호문 형식 오류(너무 짧음)");
    }
    let (nonce_bytes, ct) = blob.split_at(12);
    let nonce = Nonce::from_slice(nonce_bytes);
    let pt = cipher
        .decrypt(nonce, ct)
        .map_err(|e| anyhow::anyhow!("복호화 실패(키 불일치 또는 손상): {e}"))?;
    Ok(String::from_utf8(pt)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_recovers_plaintext() {
        let s = "my-app-secret-123";
        let enc = encrypt(s, "sk-abc-XYZ-비밀키").unwrap();
        assert_ne!(enc, "sk-abc-XYZ-비밀키", "저장값은 평문이 아니어야");
        assert_eq!(decrypt(s, &enc).unwrap(), "sk-abc-XYZ-비밀키");
    }

    #[test]
    fn empty_plaintext_stays_empty() {
        assert_eq!(encrypt("sec", "").unwrap(), "");
        assert_eq!(decrypt("sec", "").unwrap(), "");
    }

    #[test]
    fn nonce_makes_ciphertext_nondeterministic() {
        // 같은 평문도 매번 다른 암호문(nonce 랜덤) — 패턴 노출 방지.
        let a = encrypt("sec", "same").unwrap();
        let b = encrypt("sec", "same").unwrap();
        assert_ne!(a, b);
    }

    #[test]
    fn wrong_secret_fails() {
        let enc = encrypt("right", "data").unwrap();
        assert!(decrypt("wrong", &enc).is_err(), "다른 키로는 복호화 실패해야");
    }

    #[test]
    fn empty_secret_errors_when_encrypting_nonempty() {
        assert!(encrypt("", "data").is_err());
    }
}
