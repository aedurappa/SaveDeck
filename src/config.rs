//! 앱 폴더와 설정 파일.
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

/// 파이썬 v2 와 같은 포트 (서로 동기화 가능)
pub const DISCOVERY_PORT: u16 = 50011;
pub const TCP_PORT: u16 = 50012;

/// projects.json / settings.json / 토큰이 놓이는 폴더
/// - 윈도우: exe 옆
/// - 리눅스(스팀덱): ~/.config/SaveDeck (AppImage 내부는 읽기 전용)
/// - SAVEDECK_HOME 환경변수가 있으면 그 폴더 (테스트용)
pub fn app_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("SAVEDECK_HOME") {
        let p = PathBuf::from(dir);
        let _ = fs::create_dir_all(&p);
        return p;
    }
    #[cfg(windows)]
    {
        std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(|p| p.to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("."))
    }
    #[cfg(not(windows))]
    {
        let base = dirs::config_dir()
            .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".config"));
        let p = base.join("SaveDeck");
        let _ = fs::create_dir_all(&p);
        p
    }
}

pub fn settings_file() -> PathBuf {
    app_dir().join("settings.json")
}

pub fn token_file() -> PathBuf {
    app_dir().join("gdrive_token.json")
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub gdrive_client_id: String,
    #[serde(default)]
    pub gdrive_client_secret: String,
    /// "ko" / "en". 비어 있으면 운영체제 언어를 따른다.
    #[serde(default)]
    pub language: String,
}

pub fn load_settings() -> Settings {
    fs::read_to_string(settings_file())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_settings(s: &Settings) -> anyhow::Result<()> {
    fs::write(settings_file(), serde_json::to_string_pretty(s)?)?;
    Ok(())
}
