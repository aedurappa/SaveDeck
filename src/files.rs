//! 세이브 파일 스캔, 해시, 안전한 경로, 백업 순환.
use crate::projects::Project;
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, UNIX_EPOCH};

pub const CHUNK: usize = 1024 * 1024;
pub const TMP_SUFFIX: &str = ".savedeck-tmp";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileEntry {
    pub path: String,
    pub size: u64,
    pub mtime: i64,
    pub sha256: String,
}

/// 게임 하나의 상태. 목록 응답에서는 files 가 비어 있다.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Manifest {
    #[serde(default)]
    pub game_name: String,
    #[serde(default)]
    pub target_type: String,
    #[serde(default)]
    pub exists: bool,
    #[serde(default)]
    pub file_count: usize,
    #[serde(default)]
    pub total_size: u64,
    #[serde(default)]
    pub last_modified: i64,
    #[serde(default)]
    pub digest: String,
    #[serde(default)]
    pub files: Vec<FileEntry>,
}

impl Manifest {
    pub fn summary(&self) -> Manifest {
        let mut m = self.clone();
        m.files.clear();
        m
    }
}

/// 백업(.bakN)과 받는 중인 임시 파일은 동기화 대상에서 제외 (파이썬 Path.suffixes 규칙과 동일)
pub fn is_ignored(name: &str) -> bool {
    if name.ends_with(TMP_SUFFIX) {
        return true;
    }
    if name.ends_with('.') {
        return false;
    }
    name.trim_start_matches('.')
        .split('.')
        .skip(1)
        .any(|part| part.starts_with("bak"))
}

pub fn append_suffix(p: &Path, suffix: &str) -> PathBuf {
    let mut o: OsString = p.as_os_str().to_owned();
    o.push(suffix);
    PathBuf::from(o)
}

/// base 밖으로 나가는 경로(.., 드라이브 문자, 절대경로)를 거부
pub fn safe_join(base: &Path, rel: &str) -> Result<PathBuf> {
    let rel_norm = rel.replace('\\', "/");
    let mut out = base.to_path_buf();
    for part in rel_norm.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." || part.contains(':') {
            bail!(crate::tf!("허용되지 않은 경로: {}", "Path not allowed: {}", rel));
        }
        out.push(part);
    }
    Ok(out)
}

/// 프로젝트 안의 상대경로를 실제 경로로
pub fn resolve(p: &Project, rel: &str) -> Result<PathBuf> {
    let base = PathBuf::from(&p.save_path);
    if p.is_file() {
        Ok(base)
    } else {
        safe_join(&base, rel)
    }
}

fn mtime_parts(meta: &fs::Metadata) -> (i64, u128) {
    match meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()) {
        Some(d) => (d.as_secs() as i64, d.as_nanos()),
        None => (0, 0),
    }
}

type HashKey = (PathBuf, u64, u128);

fn hash_cache() -> &'static Mutex<HashMap<HashKey, String>> {
    static CACHE: OnceLock<Mutex<HashMap<HashKey, String>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let meta = fs::metadata(path)?;
    let key = (path.to_path_buf(), meta.len(), mtime_parts(&meta).1);
    if let Some(h) = hash_cache().lock().unwrap().get(&key) {
        return Ok(h.clone());
    }
    let mut f = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; CHUNK];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let hex = hex::encode(hasher.finalize());
    let mut cache = hash_cache().lock().unwrap();
    if cache.len() > 4096 {
        cache.clear();
    }
    cache.insert(key, hex.clone());
    Ok(hex)
}

fn entry(full: &Path, rel: String) -> Result<FileEntry> {
    let meta = fs::metadata(full)?;
    Ok(FileEntry {
        path: rel,
        size: meta.len(),
        mtime: mtime_parts(&meta).0,
        sha256: sha256_file(full)?,
    })
}

fn rel_string(base: &Path, full: &Path) -> Option<String> {
    let r = full.strip_prefix(base).ok()?;
    Some(
        r.components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/"),
    )
}

fn walk(base: &Path, dir: &Path, out: &mut Vec<FileEntry>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let path = e.path();
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            walk(base, &path, out);
            continue;
        }
        if !(ft.is_file() || (ft.is_symlink() && path.is_file())) {
            continue;
        }
        let name = e.file_name().to_string_lossy().into_owned();
        if is_ignored(&name) {
            continue;
        }
        if let Some(rel) = rel_string(base, &path) {
            if let Ok(fe) = entry(&path, rel) {
                out.push(fe);
            }
        }
    }
}

pub fn digest_of(files: &[FileEntry]) -> String {
    let joined = files
        .iter()
        .map(|f| format!("{}:{}", f.path, f.sha256))
        .collect::<Vec<_>>()
        .join("\n");
    hex::encode(Sha256::digest(joined.as_bytes()))
}

/// 프로젝트의 현재 상태 (파일 목록, 해시, 가장 최근 수정 시각)
pub fn scan_project(p: &Project) -> Manifest {
    let base = PathBuf::from(&p.save_path);
    let exists = base.exists();
    let mut files = Vec::new();
    if base.is_file() {
        let name = base
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if let Ok(fe) = entry(&base, name) {
            files.push(fe);
        }
    } else if base.is_dir() {
        walk(&base, &base, &mut files);
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Manifest {
        game_name: p.game_name.clone(),
        target_type: p.target_type.clone(),
        exists,
        file_count: files.len(),
        total_size: files.iter().map(|f| f.size).sum(),
        last_modified: files.iter().map(|f| f.mtime).max().unwrap_or(0),
        digest: digest_of(&files),
        files,
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct QuickStats {
    pub exists: bool,
    pub count: usize,
    pub size: u64,
    pub mtime: i64,
}

/// 화면 표시용 가벼운 통계 (해시 계산 없음)
pub fn quick_stats(p: &Project) -> QuickStats {
    fn go(dir: &Path, s: &mut QuickStats) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let path = e.path();
            if path.is_dir() {
                go(&path, s);
            } else if !is_ignored(&e.file_name().to_string_lossy()) {
                if let Ok(m) = fs::metadata(&path) {
                    s.count += 1;
                    s.size += m.len();
                    s.mtime = s.mtime.max(mtime_parts(&m).0);
                }
            }
        }
    }
    let base = PathBuf::from(&p.save_path);
    let mut s = QuickStats { exists: base.exists(), ..Default::default() };
    if base.is_file() {
        if let Ok(m) = fs::metadata(&base) {
            s.count = 1;
            s.size = m.len();
            s.mtime = mtime_parts(&m).0;
        }
    } else if base.is_dir() {
        go(&base, &mut s);
    }
    s
}

/// path.bak1 이 가장 최신 백업. 오래된 것부터 한 칸씩 밀고 넘치는 것은 지운다.
pub fn rotate_backup(path: &Path, max_backups: u32) -> Result<()> {
    if max_backups < 1 || !path.exists() {
        return Ok(());
    }
    let bak = |i: u32| append_suffix(path, &format!(".bak{i}"));
    let _ = fs::remove_file(bak(max_backups));
    for i in (1..max_backups).rev() {
        if bak(i).exists() {
            fs::rename(bak(i), bak(i + 1))?;
        }
    }
    fs::copy(path, bak(1))?;
    Ok(())
}

pub fn set_mtime(path: &Path, secs: i64) {
    if secs <= 0 {
        return;
    }
    if let Ok(f) = fs::OpenOptions::new().write(true).open(path) {
        let _ = f.set_modified(UNIX_EPOCH + Duration::from_secs(secs as u64));
    }
}

/// 받아서 검증까지 끝난 임시 파일
pub struct Staged {
    pub tmp: PathBuf,
    pub dest: PathBuf,
    pub info: FileEntry,
}

pub fn discard_staged(staged: &[Staged]) {
    for s in staged {
        let _ = fs::remove_file(&s.tmp);
    }
}

/// 임시 파일을 실제 위치로 교체 (기존 파일은 백업). 반환: 실제로 바뀐 파일 수
pub fn commit_staged(staged: Vec<Staged>, max_backups: u32) -> Result<usize> {
    let mut changed = 0;
    let mut iter = staged.into_iter();
    while let Some(s) = iter.next() {
        let result = (|| -> Result<bool> {
            if s.dest.exists() && sha256_file(&s.dest)? == s.info.sha256 {
                return Ok(false);
            }
            rotate_backup(&s.dest, max_backups)?;
            fs::rename(&s.tmp, &s.dest)?;
            set_mtime(&s.dest, s.info.mtime);
            Ok(true)
        })();
        let _ = fs::remove_file(&s.tmp);
        match result {
            Ok(true) => changed += 1,
            Ok(false) => {}
            Err(e) => {
                for rest in iter {
                    let _ = fs::remove_file(&rest.tmp);
                }
                return Err(e);
            }
        }
    }
    Ok(changed)
}
