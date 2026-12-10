//! 클라우드 동기화 규칙. 드라이브에 'SaveDeck/<게임명>/…' 실제 폴더 구조로 저장한다.
//! 실제 구글 API 는 gdrive.rs, 테스트용 가짜는 tests/ 에서 DriveApi 를 구현한다.
use crate::files::{
    append_suffix, commit_staged, discard_staged, resolve, scan_project, sha256_file, FileEntry,
    Manifest, Staged, CHUNK, TMP_SUFFIX,
};
use crate::projects::{normalize, Project};
use crate::sync_logic::{determine_action, Action};
use anyhow::{bail, Result};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{Read, Write};
use std::path::Path;

pub const FOLDER_NAME: &str = "SaveDeck";
pub const FOLDER_MIME: &str = "application/vnd.google-apps.folder";
pub const UPLOADING: &str = "uploading";

pub type Props = HashMap<String, String>;

#[derive(Debug, Clone, Default)]
pub struct Node {
    pub id: String,
    pub name: String,
    pub is_folder: bool,
    pub size: u64,
    pub props: Props,
}

pub trait DriveApi {
    /// 드라이브의 'SaveDeck' 루트 폴더 id (없으면 생성)
    fn root_folder(&mut self) -> Result<String>;
    fn children(&mut self, parent: &str, only_folders: bool) -> Result<Vec<Node>>;
    fn create_folder(&mut self, name: &str, parent: Option<&str>, props: &Props) -> Result<String>;
    fn upload_file(&mut self, local: &Path, name: &str, parent: &str, existing: Option<&str>, props: &Props) -> Result<String>;
    fn open_download(&mut self, id: &str) -> Result<Box<dyn Read>>;
    /// 영구 삭제 (폴더면 안의 내용까지)
    fn delete(&mut self, id: &str) -> Result<()>;
    /// appProperties 를 덮어쓴다(지정한 키만)
    fn set_props(&mut self, id: &str, props: &Props) -> Result<()>;
}

pub struct CloudGame {
    pub id: String,
    pub summary: Manifest,
}

pub fn safe_filename(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if "\\/:*?\"<>|".contains(c) { '_' } else { c })
        .collect();
    let s = s.trim().to_string();
    if s.is_empty() { "game".into() } else { s }
}

fn prop_i64(p: &Props, k: &str) -> i64 {
    p.get(k).and_then(|v| v.parse().ok()).unwrap_or(0)
}

pub fn list_games(api: &mut dyn DriveApi) -> Result<Vec<CloudGame>> {
    let root = api.root_folder()?;
    let mut out = Vec::new();
    for n in api.children(&root, true)? {
        let Some(digest) = n.props.get("digest") else { continue };
        out.push(CloudGame {
            id: n.id.clone(),
            summary: Manifest {
                game_name: n.props.get("game_name").cloned().unwrap_or_else(|| n.name.clone()),
                target_type: n.props.get("target_type").cloned().unwrap_or_else(|| "folder".into()),
                exists: true,
                file_count: prop_i64(&n.props, "file_count") as usize,
                total_size: prop_i64(&n.props, "total_size") as u64,
                last_modified: prop_i64(&n.props, "last_modified"),
                digest: digest.clone(),
                files: Vec::new(),
            },
        });
    }
    Ok(out)
}

/// 게임 폴더 전체: (상대경로 -> 파일), (상대경로 -> 폴더 id)
fn tree(api: &mut dyn DriveApi, game_id: &str) -> Result<(BTreeMap<String, Node>, HashMap<String, String>)> {
    let mut files = BTreeMap::new();
    let mut dirs = HashMap::from([(String::new(), game_id.to_string())]);
    let mut stack = vec![(String::new(), game_id.to_string())];
    while let Some((rel, id)) = stack.pop() {
        for c in api.children(&id, false)? {
            let path = if rel.is_empty() { c.name.clone() } else { format!("{rel}/{}", c.name) };
            if c.is_folder {
                dirs.insert(path.clone(), c.id.clone());
                stack.push((path, c.id.clone()));
            } else {
                files.insert(path, c);
            }
        }
    }
    Ok((files, dirs))
}

fn ensure_dir(api: &mut dyn DriveApi, dirs: &mut HashMap<String, String>, rel: &str) -> Result<String> {
    if let Some(id) = dirs.get(rel) {
        return Ok(id.clone());
    }
    let (parent, name) = match rel.rfind('/') {
        Some(i) => (&rel[..i], &rel[i + 1..]),
        None => ("", rel),
    };
    let pid = ensure_dir(api, dirs, parent)?;
    let id = api.create_folder(name, Some(&pid), &Props::new())?;
    dirs.insert(rel.to_string(), id.clone());
    Ok(id)
}

fn game_props(name: &str, m: &Manifest) -> Props {
    HashMap::from([
        ("game_name".to_string(), name.to_string()),
        ("target_type".to_string(), m.target_type.clone()),
        ("digest".to_string(), m.digest.clone()),
        ("last_modified".to_string(), m.last_modified.to_string()),
        ("file_count".to_string(), m.file_count.to_string()),
        ("total_size".to_string(), m.total_size.to_string()),
    ])
}

/// 로컬 상태를 드라이브 폴더에 맞춘다. 바뀐 파일만 올리고 로컬에 없는 파일은 지운다.
/// 반환: 올린 파일 수
pub fn upload_game(
    api: &mut dyn DriveApi,
    project: &Project,
    manifest: &Manifest,
    game_id: Option<&str>,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<usize> {
    let props = game_props(&project.game_name, manifest);
    let uploading = HashMap::from([("digest".to_string(), UPLOADING.to_string())]);
    // 도중에 끊겨도 '완료된 상태'로 오해되지 않도록 digest 를 먼저 무효화
    let game_id = match game_id {
        Some(id) => {
            api.set_props(id, &uploading)?;
            id.to_string()
        }
        None => {
            let root = api.root_folder()?;
            let mut p = props.clone();
            p.insert("digest".into(), UPLOADING.into());
            api.create_folder(&safe_filename(&project.game_name), Some(&root), &p)?
        }
    };

    let (remote_files, mut dirs) = tree(api, &game_id)?;
    let total: u64 = manifest.files.iter().map(|f| f.size).sum();
    let mut done = 0u64;
    let mut uploaded = 0;

    for f in &manifest.files {
        let remote = remote_files.get(&f.path);
        let same = remote.and_then(|r| r.props.get("sha256")).map(|s| s == &f.sha256).unwrap_or(false);
        if !same {
            let (parent_rel, name) = match f.path.rfind('/') {
                Some(i) => (&f.path[..i], &f.path[i + 1..]),
                None => ("", f.path.as_str()),
            };
            let parent = ensure_dir(api, &mut dirs, parent_rel)?;
            let fprops = HashMap::from([
                ("sha256".to_string(), f.sha256.clone()),
                ("mtime".to_string(), f.mtime.to_string()),
            ]);
            api.upload_file(&resolve(project, &f.path)?, name, &parent, remote.map(|r| r.id.as_str()), &fprops)?;
            uploaded += 1;
        }
        done += f.size;
        progress(done, total);
    }

    for (rel, node) in &remote_files {
        if !manifest.files.iter().any(|f| &f.path == rel) {
            api.delete(&node.id)?;
        }
    }

    api.set_props(&game_id, &props)?;
    Ok(uploaded)
}

/// 드라이브 폴더의 파일을 받아 해시 검증 후 백업과 함께 교체. 반환: 바뀐 파일 수
pub fn download_game(
    api: &mut dyn DriveApi,
    game_id: &str,
    project: &Project,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<usize> {
    let (remote_files, _) = tree(api, game_id)?;
    if project.is_file() && remote_files.len() != 1 {
        bail!(crate::tf!("파일 타입인데 클라우드에는 파일이 {}개 있습니다.", "Type is 'file' but the cloud has {} files.", remote_files.len()));
    }

    let mut todo: Vec<(String, std::path::PathBuf, FileEntry)> = Vec::new();
    for (rel, n) in &remote_files {
        let info = FileEntry {
            path: rel.clone(),
            size: n.size,
            mtime: n.props.get("mtime").and_then(|v| v.parse().ok()).unwrap_or(0),
            sha256: n.props.get("sha256").cloned().unwrap_or_default(),
        };
        let dest = resolve(project, rel)?;
        if dest.exists() && sha256_file(&dest).map(|h| h == info.sha256).unwrap_or(false) {
            continue;
        }
        todo.push((n.id.clone(), dest, info));
    }

    let total: u64 = todo.iter().map(|t| t.2.size).sum();
    let mut done = 0u64;
    let mut staged: Vec<Staged> = Vec::new();
    let mut buf = vec![0u8; CHUNK];
    let result = (|| -> Result<()> {
        for (id, dest, info) in todo {
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)?;
            }
            let tmp = append_suffix(&dest, TMP_SUFFIX);
            let mut out = fs::File::create(&tmp)?;
            staged.push(Staged { tmp, dest, info: info.clone() });
            let mut src = api.open_download(&id)?;
            let mut hasher = Sha256::new();
            loop {
                let n = src.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                out.write_all(&buf[..n])?;
                hasher.update(&buf[..n]);
                done += n as u64;
                progress(done, total);
            }
            if hex::encode(hasher.finalize()) != info.sha256 {
                bail!(crate::tf!("해시 불일치: {}", "Hash mismatch: {}", info.path));
            }
        }
        Ok(())
    })();
    if let Err(e) = result {
        discard_staged(&staged);
        return Err(e);
    }
    commit_staged(staged, project.max_backups)
}

/// 이름이 같은 클라우드 게임 폴더를 영구 삭제. 반환: 지운 개수
pub fn delete_game(api: &mut dyn DriveApi, name: &str) -> Result<usize> {
    let key = normalize(name);
    let hits: Vec<String> = list_games(api)?
        .into_iter()
        .filter(|g| normalize(&g.summary.game_name) == key)
        .map(|g| g.id)
        .collect();
    for id in &hits {
        api.delete(id)?;
    }
    Ok(hits.len())
}

pub fn sync_with_cloud(
    api: &mut dyn DriveApi,
    projects: &[Project],
    names: &[String],
    log: &dyn Fn(String),
    progress: &mut dyn FnMut(usize, usize, u64, u64),
) -> Result<()> {
    let remote: HashMap<String, CloudGame> = list_games(api)?
        .into_iter()
        .map(|g| (normalize(&g.summary.game_name), g))
        .collect();
    let selected: Vec<&Project> = projects.iter().filter(|p| names.contains(&p.game_name)).collect();
    let total = selected.len();

    for (idx, p) in selected.iter().enumerate() {
        progress(idx, total, 0, 0);
        let name = &p.game_name;
        let remote = remote.get(&normalize(name));
        let m = scan_project(p);

        let action = match remote {
            None if m.file_count == 0 => {
                log(crate::tf!("[{}] 로컬과 클라우드 모두 세이브 없음", "[{}] No save locally or in the cloud", name));
                continue;
            }
            None => {
                log(crate::tf!("[{}] 클라우드에 없음 -> 업로드", "[{}] Not in the cloud -> upload", name));
                Action::Send
            }
            // 이전 업로드가 중간에 끊긴 폴더는 믿지 않고 다시 올린다
            Some(r) if r.summary.digest == UPLOADING && m.file_count > 0 => {
                log(crate::tf!("[{}] 클라우드 업로드가 미완료 상태 -> 다시 업로드", "[{}] Previous upload was incomplete -> upload again", name));
                Action::Send
            }
            Some(r) => {
                let a = determine_action(&m, &r.summary);
                log(format!("[{name}] {}", a.text()));
                a
            }
        };

        let mut cb = |d: u64, s: u64| progress(idx, total, d, s);
        let result = match action {
            Action::Send => upload_game(api, p, &m, remote.map(|r| r.id.as_str()), &mut cb)
                .map(|n| Some(crate::tf!("[{}] 업로드 완료 ({}개 파일 올림)", "[{}] Uploaded ({} files)", name, n))),
            Action::Receive => download_game(api, &remote.unwrap().id, p, &mut cb)
                .map(|n| Some(crate::tf!("[{}] 다운로드 완료 ({}개 파일 갱신)", "[{}] Downloaded ({} files updated)", name, n))),
            _ => Ok(None),
        };
        match result {
            Ok(Some(t)) => log(t),
            Ok(None) => {}
            Err(e) => log(crate::tf!("[{}] 실패: {}", "[{}] Failed: {}", name, e)),
        }
    }
    progress(total, total, 0, 0);
    Ok(())
}
