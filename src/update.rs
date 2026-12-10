//! 업데이트: GitHub 릴리스에서 새 버전을 찾아 받고, 실행 파일을 바꾼다.
//! - 윈도우: 실행 중인 exe 는 덮어쓸 수 없으므로 이름을 .old 로 바꾸고 새 파일을 그 자리에 둔다.
//!   .old 는 다음 실행 때 지운다.
//! - 리눅스(스팀덱): 실행 중인 AppImage 파일($APPIMAGE)을 새 파일로 바꾼다.
//! 게임 목록, 설정, 로그인 파일은 건드리지 않는다.
use crate::i18n::t;
use crate::{tf, APP_VERSION};
use anyhow::{anyhow, bail, Context, Result};
use reqwest::blocking::Client;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const REPO: &str = "aedurappa/SaveDeck";
pub const REPO_URL: &str = "https://github.com/aedurappa/SaveDeck";
pub const RELEASES_URL: &str = "https://github.com/aedurappa/SaveDeck/releases";
const API_LATEST: &str = "https://api.github.com/repos/aedurappa/SaveDeck/releases/latest";
const USER_AGENT: &str = "SaveDeck-updater";

#[derive(Debug, Clone)]
pub struct Release {
    pub version: String,
    pub notes: String,
    pub page: String,
    pub asset_name: String,
    pub asset_url: String,
    pub asset_size: u64,
    /// GitHub 이 알려 주는 파일 해시 (있을 때만)
    pub sha256: Option<String>,
}

/// "v2.1", "2.1.0" → [2, 1, 0]
fn parse_version(s: &str) -> Vec<u64> {
    s.trim()
        .trim_start_matches(['v', 'V'])
        .split(['.', '-', '+'])
        .map_while(|p| p.parse::<u64>().ok())
        .collect()
}

/// a 가 b 보다 새 버전이면 true
pub fn is_newer(a: &str, b: &str) -> bool {
    let (mut x, mut y) = (parse_version(a), parse_version(b));
    let n = x.len().max(y.len());
    x.resize(n, 0);
    y.resize(n, 0);
    x > y
}

/// 이 기기에 맞는 릴리스 파일 이름인지
fn asset_matches(name: &str) -> bool {
    if cfg!(windows) {
        name.eq_ignore_ascii_case("SaveDeck.exe")
    } else if running_appimage().is_some() {
        name.ends_with(".AppImage")
    } else {
        name == "savedeck-linux-x86_64"
    }
}

fn running_appimage() -> Option<PathBuf> {
    if cfg!(windows) {
        return None;
    }
    std::env::var_os("APPIMAGE").map(PathBuf::from).filter(|p| p.is_file())
}

/// 바꿔 끼울 실행 파일 (AppImage 로 실행 중이면 AppImage 파일)
pub fn target_file() -> Result<PathBuf> {
    if let Some(p) = running_appimage() {
        return Ok(p);
    }
    std::env::current_exe().context("current_exe")
}

fn http() -> Result<Client> {
    Ok(Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(600))
        .build()?)
}

/// 최신 릴리스 확인. 새 버전이 없으면 None.
pub fn check_latest() -> Result<Option<Release>> {
    let rel = fetch_latest()?;
    Ok(if is_newer(&rel.version, APP_VERSION) { Some(rel) } else { None })
}

/// 버전과 관계없이 최신 릴리스 정보 (이 기기용 파일 포함)
pub fn fetch_latest() -> Result<Release> {
    let resp = http()?
        .get(API_LATEST)
        .header("Accept", "application/vnd.github+json")
        .send()?;
    if resp.status().as_u16() == 404 {
        bail!(t("아직 올라온 릴리스가 없습니다.", "No releases have been published yet."));
    }
    if !resp.status().is_success() {
        bail!(tf!("GitHub 응답 오류 {}", "GitHub returned an error {}", resp.status().as_u16()));
    }
    let v: Value = resp.json()?;
    let tag = v["tag_name"].as_str().unwrap_or_default().to_string();
    if tag.is_empty() {
        bail!(t("릴리스 정보를 읽지 못했습니다.", "Could not read the release information."));
    }
    let asset = v["assets"]
        .as_array()
        .and_then(|a| a.iter().find(|x| asset_matches(x["name"].as_str().unwrap_or_default())))
        .ok_or_else(|| anyhow!(tf!("새 버전 {}에 이 기기용 파일이 없습니다.", "Version {} has no file for this device.", tag)))?;
    Ok(Release {
        version: tag.trim_start_matches(['v', 'V']).to_string(),
        notes: v["body"].as_str().unwrap_or_default().trim().to_string(),
        page: v["html_url"].as_str().unwrap_or(RELEASES_URL).to_string(),
        asset_name: asset["name"].as_str().unwrap_or_default().to_string(),
        asset_url: asset["browser_download_url"].as_str().unwrap_or_default().to_string(),
        asset_size: asset["size"].as_u64().unwrap_or(0),
        sha256: asset["digest"]
            .as_str()
            .and_then(|d| d.strip_prefix("sha256:"))
            .map(|s| s.to_ascii_lowercase()),
    })
}

fn new_path(target: &Path) -> PathBuf {
    crate::files::append_suffix(target, ".new")
}

fn old_path(target: &Path) -> PathBuf {
    crate::files::append_suffix(target, ".old")
}

/// 새 파일을 실행 파일 옆(target.new)에 받는다. progress(받은 바이트, 전체 바이트)
pub fn download(rel: &Release, target: &Path, progress: &dyn Fn(u64, u64)) -> Result<PathBuf> {
    let dest = new_path(target);
    let mut resp = http()?.get(&rel.asset_url).send()?;
    if !resp.status().is_success() {
        bail!(tf!("내려받기 실패 ({})", "Download failed ({})", resp.status().as_u16()));
    }
    let total = resp.content_length().unwrap_or(rel.asset_size);
    let mut f = fs::File::create(&dest).with_context(|| dest.display().to_string())?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut got = 0u64;
    let r = (|| -> Result<()> {
        loop {
            let n = resp.read(&mut buf)?;
            if n == 0 {
                break;
            }
            f.write_all(&buf[..n])?;
            hasher.update(&buf[..n]);
            got += n as u64;
            progress(got, total);
        }
        f.flush()?;
        Ok(())
    })();
    drop(f);
    if let Err(e) = r {
        let _ = fs::remove_file(&dest);
        return Err(e);
    }
    if rel.asset_size > 0 && got != rel.asset_size {
        let _ = fs::remove_file(&dest);
        bail!(t("받은 파일 크기가 맞지 않습니다. 다시 시도하십시오.", "The downloaded file size does not match. Please try again."));
    }
    if let Some(want) = &rel.sha256 {
        if hex::encode(hasher.finalize()) != *want {
            let _ = fs::remove_file(&dest);
            bail!(t("받은 파일이 손상되었습니다. 다시 시도하십시오.", "The downloaded file is damaged. Please try again."));
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dest, fs::Permissions::from_mode(0o755))?;
    }
    Ok(dest)
}

/// 받은 파일(target.new)로 실행 파일을 바꾼다.
pub fn install(target: &Path) -> Result<()> {
    let new = new_path(target);
    if !new.is_file() {
        bail!(t("받은 파일이 없습니다.", "The downloaded file is missing."));
    }
    if cfg!(windows) {
        let old = old_path(target);
        let _ = fs::remove_file(&old);
        fs::rename(target, &old).context(t("기존 파일 이름 바꾸기 실패", "Failed to rename the current file"))?;
        if let Err(e) = fs::rename(&new, target) {
            let _ = fs::rename(&old, target); // 되돌리기
            return Err(anyhow!(e).context(t("새 파일로 바꾸기 실패", "Failed to put the new file in place")));
        }
    } else {
        // 리눅스는 실행 중인 파일도 이름 바꾸기로 덮어쓸 수 있다
        fs::rename(&new, target).context(t("새 파일로 바꾸기 실패", "Failed to put the new file in place"))?;
    }
    Ok(())
}

/// 새 버전으로 다시 시작 (호출한 쪽은 바로 창을 닫는다)
pub fn restart(target: &Path) -> Result<()> {
    let mut cmd = std::process::Command::new(target);
    if let Some(dir) = target.parent() {
        cmd.current_dir(dir);
    }
    // 새 프로그램이 이전 프로그램이 닫히기(포트 해제)를 잠깐 기다리게 한다
    cmd.env("SAVEDECK_RESTARTED", "1");
    cmd.spawn().context(t("다시 시작 실패", "Failed to restart"))?;
    Ok(())
}

/// 시작할 때: 지난 업데이트가 남긴 .old / .new 파일 정리
pub fn cleanup() {
    if let Ok(target) = target_file() {
        let _ = fs::remove_file(old_path(&target));
        let _ = fs::remove_file(new_path(&target));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_compare() {
        assert!(is_newer("v2.1", "2.0"));
        assert!(is_newer("2.0.1", "2.0"));
        assert!(is_newer("v10.0", "9.9"));
        assert!(!is_newer("v2.0", "2.0"));
        assert!(!is_newer("2.0.0", "2.0"));
        assert!(!is_newer("v1.9", "2.0"));
        assert!(!is_newer("", "2.0"));
    }
}
