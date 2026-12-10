//! 구글 드라이브를 메모리 가짜로 대체해 클라우드 규칙을 검증.
use anyhow::Result;
use savedeck::cloud::{delete_game, list_games, sync_with_cloud, DriveApi, Node, Props, UPLOADING};
use savedeck::files::{scan_project, set_mtime};
use savedeck::projects::Project;
use std::collections::BTreeMap;
use std::fs;
use std::io::{Cursor, Read};
use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

struct N {
    name: String,
    parent: Option<String>,
    folder: bool,
    props: Props,
    data: Vec<u8>,
}

#[derive(Default)]
struct Fake {
    nodes: BTreeMap<String, N>,
    n: u32,
    uploads: Vec<String>,
}

impl Fake {
    fn new_node(&mut self, n: N) -> String {
        self.n += 1;
        let id = format!("id{}", self.n);
        self.nodes.insert(id.clone(), n);
        id
    }
    fn path_of(&self, mut id: String) -> String {
        let mut parts = Vec::new();
        while let Some(n) = self.nodes.get(&id) {
            parts.push(n.name.clone());
            match &n.parent {
                Some(p) => id = p.clone(),
                None => break,
            }
        }
        parts.reverse();
        parts.join("/")
    }
    fn file_tree(&self) -> Vec<String> {
        let mut v: Vec<String> = self.nodes.iter().filter(|(_, n)| !n.folder).map(|(id, _)| self.path_of(id.clone())).collect();
        v.sort();
        v
    }
}

impl DriveApi for Fake {
    fn root_folder(&mut self) -> Result<String> {
        if let Some((id, _)) = self.nodes.iter().find(|(_, n)| n.parent.is_none() && n.name == "SaveDeck") {
            return Ok(id.clone());
        }
        self.create_folder("SaveDeck", None, &Props::new())
    }
    fn children(&mut self, parent: &str, only_folders: bool) -> Result<Vec<Node>> {
        Ok(self
            .nodes
            .iter()
            .filter(|(_, n)| n.parent.as_deref() == Some(parent) && (!only_folders || n.folder))
            .map(|(id, n)| Node { id: id.clone(), name: n.name.clone(), is_folder: n.folder, size: n.data.len() as u64, props: n.props.clone() })
            .collect())
    }
    fn create_folder(&mut self, name: &str, parent: Option<&str>, props: &Props) -> Result<String> {
        Ok(self.new_node(N { name: name.into(), parent: parent.map(String::from), folder: true, props: props.clone(), data: vec![] }))
    }
    fn upload_file(&mut self, local: &Path, name: &str, parent: &str, existing: Option<&str>, props: &Props) -> Result<String> {
        let data = fs::read(local)?;
        let id = match existing {
            Some(id) => {
                let n = self.nodes.get_mut(id).unwrap();
                n.data = data;
                n.props = props.clone();
                id.to_string()
            }
            None => self.new_node(N { name: name.into(), parent: Some(parent.into()), folder: false, props: props.clone(), data }),
        };
        let p = self.path_of(id.clone());
        self.uploads.push(p);
        Ok(id)
    }
    fn open_download(&mut self, id: &str) -> Result<Box<dyn Read>> {
        Ok(Box::new(Cursor::new(self.nodes[id].data.clone())))
    }
    fn delete(&mut self, id: &str) -> Result<()> {
        let kids: Vec<String> = self.nodes.iter().filter(|(_, n)| n.parent.as_deref() == Some(id)).map(|(k, _)| k.clone()).collect();
        for k in kids {
            self.delete(&k)?;
        }
        self.nodes.remove(id);
        Ok(())
    }
    fn set_props(&mut self, id: &str, props: &Props) -> Result<()> {
        self.nodes.get_mut(id).unwrap().props.extend(props.clone());
        Ok(())
    }
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64
}

struct Env {
    _tmp: tempfile::TempDir,
    a: std::path::PathBuf,
    b: std::path::PathBuf,
    pa: Vec<Project>,
    pb: Vec<Project>,
    drive: Fake,
}

fn env() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("A/save");
    let b = tmp.path().join("B/save");
    fs::create_dir_all(a.join("slot")).unwrap();
    let big: Vec<u8> = (0..500_000u32).map(|i| (i % 253) as u8).collect();
    fs::write(a.join("slot/0.sav"), big).unwrap();
    fs::write(a.join("한글.json"), b"{}").unwrap();
    set_mtime(&a.join("slot/0.sav"), now() - 100);
    set_mtime(&a.join("한글.json"), now() - 100);
    let mk = |p: &Path| vec![Project { game_name: "게임/X".into(), save_path: p.to_string_lossy().into(), target_type: "folder".into(), max_backups: 2 }];
    Env { pa: mk(&a), pb: mk(&b), a, b, _tmp: tmp, drive: Fake::default() }
}

fn sync(drive: &mut Fake, p: &[Project]) -> String {
    let out = Mutex::new(Vec::new());
    sync_with_cloud(drive, p, &[p[0].game_name.clone()], &|s| out.lock().unwrap().push(s), &mut |_, _, _, _| {}).unwrap();
    out.into_inner().unwrap().join("\n")
}

#[test]
fn real_folder_structure_and_roundtrip() {
    let mut e = env();
    sync(&mut e.drive, &e.pa);
    assert_eq!(e.drive.file_tree(), vec!["SaveDeck/게임_X/slot/0.sav", "SaveDeck/게임_X/한글.json"]);
    sync(&mut e.drive, &e.pb);
    assert_eq!(scan_project(&e.pa[0]).digest, scan_project(&e.pb[0]).digest);
    assert!(sync(&mut e.drive, &e.pb).contains("동일"));
}

#[test]
fn only_changed_files_and_backup() {
    let mut e = env();
    sync(&mut e.drive, &e.pa);
    sync(&mut e.drive, &e.pb);
    e.drive.uploads.clear();
    fs::write(e.b.join("한글.json"), br#"{"v":2}"#).unwrap();
    sync(&mut e.drive, &e.pb);
    assert_eq!(e.drive.uploads, vec!["SaveDeck/게임_X/한글.json"]);
    sync(&mut e.drive, &e.pa);
    assert_eq!(fs::read(e.a.join("한글.json")).unwrap(), br#"{"v":2}"#);
    assert!(e.a.join("한글.json.bak1").exists());
}

#[test]
fn removed_local_file_removed_in_cloud() {
    let mut e = env();
    sync(&mut e.drive, &e.pa);
    fs::remove_file(e.a.join("한글.json")).unwrap();
    fs::write(e.a.join("slot/0.sav"), b"new").unwrap();
    sync(&mut e.drive, &e.pa);
    assert_eq!(e.drive.file_tree(), vec!["SaveDeck/게임_X/slot/0.sav"]);
}

#[test]
fn incomplete_upload_is_retried() {
    let mut e = env();
    sync(&mut e.drive, &e.pa);
    let gid = list_games(&mut e.drive).unwrap()[0].id.clone();
    e.drive.nodes.get_mut(&gid).unwrap().props.insert("digest".into(), UPLOADING.into());
    assert!(sync(&mut e.drive, &e.pa).contains("미완료"));
    assert_ne!(list_games(&mut e.drive).unwrap()[0].summary.digest, UPLOADING);
}

#[test]
fn delete_game_folder() {
    let mut e = env();
    sync(&mut e.drive, &e.pa);
    assert_eq!(delete_game(&mut e.drive, "게임/x").unwrap(), 1);
    assert!(e.drive.file_tree().is_empty());
    assert!(list_games(&mut e.drive).unwrap().is_empty());
}
