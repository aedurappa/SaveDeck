//! 등록된 게임 목록 (projects.json, 파이썬 v2 와 같은 형식).
use crate::config::app_dir;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub game_name: String,
    pub save_path: String,
    #[serde(default = "default_type")]
    pub target_type: String,
    #[serde(default = "default_backups")]
    pub max_backups: u32,
}

fn default_type() -> String {
    "folder".into()
}

fn default_backups() -> u32 {
    3
}

impl Project {
    pub fn is_file(&self) -> bool {
        self.target_type == "file"
    }
}

pub fn normalize(name: &str) -> String {
    name.trim().to_lowercase()
}

pub fn find_project<'a>(projects: &'a [Project], name: &str) -> Option<&'a Project> {
    let key = normalize(name);
    projects.iter().find(|p| normalize(&p.game_name) == key)
}

pub fn project_file() -> PathBuf {
    app_dir().join("projects.json")
}

pub fn load_projects() -> Vec<Project> {
    let Ok(text) = fs::read_to_string(project_file()) else {
        return Vec::new();
    };
    let Ok(values) = serde_json::from_str::<Vec<serde_json::Value>>(&text) else {
        return Vec::new();
    };
    values
        .into_iter()
        .filter_map(|v| serde_json::from_value(v).ok())
        .collect()
}

/// 쓰는 도중 꺼져도 목록이 깨지지 않게 임시 파일에 쓴 뒤 교체
pub fn save_projects(projects: &[Project]) -> Result<()> {
    let path = project_file();
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(projects)?)?;
    fs::rename(&tmp, &path)?;
    Ok(())
}
