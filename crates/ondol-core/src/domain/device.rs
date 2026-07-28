//! 회원 디바이스 도메인 (D-172) — 순수 규칙만. DB/HTTP 무의존.
//!
//! 앱은 기기가 여럿이다. 폰을 잃어버리면 **그 기기만** 끊을 수 있어야 하고, 푸시는 기기별로
//! 나가야 하며, 처음 보는 기기의 로그인은 알려야 한다. 그 판단들의 규칙이 여기 모인다.
//!
//! **`device_id` 는 클라이언트가 주장하는 값**이라는 점이 이 모듈의 전제다. 그래서 스키마는
//! `(user_id, device_id)` 를 PK 로 두어 주장의 사정거리를 회원 안으로 가두고, 여기서는
//! 그 주장을 **정규화·검증**한 뒤에야 받아들인다.

/// 기기 등록에 쓸 수 있는 플랫폼.
///
/// `Web` 은 열어 두되 지금은 채우지 않는다 (D-172): 웹 세션은 `tower_sessions` 가 소유하는
/// 불투명 테이블이라, 기기 목록에 넣으려면 **남의 스키마를 건드려야** 한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Ios,
    Android,
    Web,
}

impl Platform {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ios" => Some(Platform::Ios),
            "android" => Some(Platform::Android),
            "web" => Some(Platform::Web),
            _ => None,
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Platform::Ios => "ios",
            Platform::Android => "android",
            Platform::Web => "web",
        }
    }
}

/// 기기 등록이 거부되는 이유.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceError {
    /// `device_id` 가 비었거나 형식이 아니다
    InvalidDeviceId,
    /// 지원하지 않는 플랫폼
    UnknownPlatform,
}

/// 앱이 보내온 기기 정보 — 검증·정규화를 거친 값.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceRegistration {
    pub device_id: String,
    pub platform: Platform,
    pub model: String,
    pub os_version: String,
    pub app_version: String,
}

/// 자유 입력 필드의 상한 — 길이를 안 자르면 기기 목록 한 줄이 화면을 먹는다.
const TEXT_MAX: usize = 100;
/// `device_id` 상한. UUID(32~36자)를 넉넉히 담되 무한히 받지는 않는다.
const DEVICE_ID_MAX: usize = 64;

fn clip(raw: &str) -> String {
    raw.trim().chars().take(TEXT_MAX).collect()
}

/// 클라이언트가 주장한 기기 정보를 검증·정규화한다 (순수).
///
/// `device_id` 는 **인쇄 가능한 ASCII 로 제한**한다. 목록·로그·푸시 대상 지정에 그대로 실려
/// 다니는 값이라, 제어문자나 공백이 섞이면 같은 기기가 여러 줄로 보이고 로그도 더러워진다.
pub fn validate_registration(
    device_id: &str,
    platform: &str,
    model: &str,
    os_version: &str,
    app_version: &str,
) -> Result<DeviceRegistration, DeviceError> {
    let id = device_id.trim();
    if id.is_empty()
        || id.len() > DEVICE_ID_MAX
        || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(DeviceError::InvalidDeviceId);
    }
    let platform = Platform::parse(platform).ok_or(DeviceError::UnknownPlatform)?;
    Ok(DeviceRegistration {
        device_id: id.to_string(),
        platform,
        model: clip(model),
        os_version: clip(os_version),
        app_version: clip(app_version),
    })
}

/// 회원 한 명이 가질 수 있는 활성 기기 수 상한.
pub const MAX_ACTIVE_DEVICES: usize = 20;

/// 목록에 남길 기기 하나(상한 판정 입력) — 마지막 사용 시각만 있으면 된다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceSlot {
    pub device_id: String,
    /// 마지막 사용(unix secs)
    pub last_seen_at: i64,
}

/// 새 기기를 등록할 때 **밀어낼** 기기를 고른다 (순수).
///
/// 상한을 넘으면 **가장 오래 쓰지 않은** 것부터 폐기한다 — 최근 것을 끊으면 지금 쓰던 사람이
/// 튕긴다. 이미 있는 기기의 재등록은 새 자리를 차지하지 않으므로 아무것도 밀어내지 않는다.
pub fn devices_to_evict(existing: &[DeviceSlot], incoming_device_id: &str) -> Vec<String> {
    if existing.iter().any(|d| d.device_id == incoming_device_id) {
        return Vec::new();
    }
    let over = (existing.len() + 1).saturating_sub(MAX_ACTIVE_DEVICES);
    if over == 0 {
        return Vec::new();
    }
    let mut by_age = existing.to_vec();
    // 오래된 것부터. 같은 시각이면 id 로 정해 **결과가 흔들리지 않게** 한다.
    by_age.sort_by(|a, b| a.last_seen_at.cmp(&b.last_seen_at).then(a.device_id.cmp(&b.device_id)));
    by_age.into_iter().take(over).map(|d| d.device_id).collect()
}

/// `last_seen_at` 갱신 주기 — 매 요청 쓰면 읽기 위주 테이블이 쓰기 폭증한다.
pub const LAST_SEEN_THROTTLE_SECS: i64 = 900;

/// 마지막 사용 시각을 지금 갱신할 것인가 (순수).
pub fn should_touch_last_seen(last_seen_at: i64, now: i64) -> bool {
    now - last_seen_at >= LAST_SEEN_THROTTLE_SECS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_device_ids_that_would_pollute_lists_and_logs() {
        for bad in ["", "   ", "has space", "new\nline", "세미콜론;", &"x".repeat(65)] {
            assert_eq!(
                validate_registration(bad, "ios", "", "", ""),
                Err(DeviceError::InvalidDeviceId),
                "거부해야 한다: {bad:?}"
            );
        }
        assert!(validate_registration("a1b2-c3_d4", "ios", "", "", "").is_ok());
    }

    #[test]
    fn platform_is_a_closed_set() {
        assert_eq!(
            validate_registration("dev1", "windows", "", "", ""),
            Err(DeviceError::UnknownPlatform)
        );
        // 대소문자·공백은 흡수한다(클라이언트마다 표기가 다르다).
        let r = validate_registration("dev1", " IOS ", "", "", "").unwrap();
        assert_eq!(r.platform.as_str(), "ios");
    }

    #[test]
    fn free_text_fields_are_clipped() {
        let r = validate_registration("dev1", "ios", &"m".repeat(500), "  17.2  ", "1.0").unwrap();
        assert_eq!(r.model.chars().count(), TEXT_MAX, "긴 모델명이 목록을 먹으면 안 된다");
        assert_eq!(r.os_version, "17.2", "공백은 다듬는다");
    }

    fn slots(n: usize) -> Vec<DeviceSlot> {
        (0..n)
            .map(|i| DeviceSlot { device_id: format!("d{i:02}"), last_seen_at: 1_000 + i as i64 })
            .collect()
    }

    #[test]
    fn under_the_limit_nothing_is_evicted() {
        assert!(devices_to_evict(&slots(MAX_ACTIVE_DEVICES - 1), "new").is_empty());
    }

    #[test]
    fn oldest_is_evicted_first_not_the_one_in_use() {
        let evicted = devices_to_evict(&slots(MAX_ACTIVE_DEVICES), "new");
        assert_eq!(evicted, vec!["d00".to_string()], "가장 오래 쓰지 않은 기기가 나간다");
    }

    #[test]
    fn re_registering_an_existing_device_evicts_nothing() {
        // 이미 있는 기기는 새 자리를 차지하지 않는다 — 아니면 앱을 켤 때마다 남의 기기가 끊긴다.
        let existing = slots(MAX_ACTIVE_DEVICES);
        assert!(devices_to_evict(&existing, "d05").is_empty());
    }

    #[test]
    fn eviction_is_deterministic_when_timestamps_tie() {
        let tied: Vec<DeviceSlot> = (0..MAX_ACTIVE_DEVICES)
            .map(|i| DeviceSlot { device_id: format!("d{i:02}"), last_seen_at: 5 })
            .collect();
        assert_eq!(devices_to_evict(&tied, "new"), devices_to_evict(&tied, "new"));
    }

    #[test]
    fn last_seen_is_throttled() {
        assert!(!should_touch_last_seen(1_000, 1_000 + LAST_SEEN_THROTTLE_SECS - 1));
        assert!(should_touch_last_seen(1_000, 1_000 + LAST_SEEN_THROTTLE_SECS));
    }
}
