//! 파생 사이트가 AI 저작 스튜디오를 늘릴 때 쓰는 창구 (D-329).
//!
//! 핸들러에서 [`StudioProject`] 를 받으면 스튜디오 권한과 책의 주인(또는 관리자)임이 확인된 것이다.
//! 경로의 책 번호 이름은 `{id}` 여야 한다 — 다른 이름이면 열지 않고 `/studio` 로 보낸다.
//! 확인하는 것은 **책까지**다. 절 번호를 함께 받으면 `WHERE id=$1 AND project_id=$2` 로 다시 확인할 것.
//! 판정 함수는 열지 않는다 — 따로 부를 수 있으면 부르는 것을 잊을 수도 있다 (D-231).
pub use crate::handlers::studio::{ProjectFull, StudioProject};
