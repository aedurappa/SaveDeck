//! SaveDeck core: 파일 스캔/백업, P2P 프로토콜, 기기 발견, 구글 드라이브 동기화.
//! 통신 규칙과 파일 형식은 파이썬 v2 와 같아서 두 버전이 서로 동기화된다.

pub mod client;
pub mod cloud;
pub mod config;
pub mod discovery;
pub mod files;
pub mod gdrive;
pub mod i18n;
pub mod projects;
pub mod protocol;
pub mod server;
pub mod sync_logic;
pub mod update;

pub const APP_NAME: &str = "SaveDeck";
pub const APP_VERSION: &str = "2.00";
pub const APP_AUTHOR: &str = "Aedurappa";

/// 다른 스레드에서 UI 로그로 보내는 함수
pub type Log = std::sync::Arc<dyn Fn(String) + Send + Sync>;
