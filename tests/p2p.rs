//! 두 '기기'(임시 폴더 2개)를 로컬 루프백으로 동기화해 보는 테스트.
use savedeck::client::{sync_with_peer, PeerClient};
use savedeck::files::{safe_join, scan_project};
use savedeck::projects::Project;
use savedeck::protocol::{recv_msg, send_msg};
use savedeck::server::SyncServer;
use savedeck::Log;
use serde_json::json;
use std::fs;
use std::net::TcpStream;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64
}

fn project(root: &Path, name: &str, ttype: &str) -> Project {
    let p = if ttype == "folder" { root.join("save") } else { root.join("save.dat") };
    Project { game_name: name.into(), save_path: p.to_string_lossy().into(), target_type: ttype.into(), max_backups: 2 }
}

fn write(root: &Path, rel: &str, data: &[u8], mtime: i64) {
    let p = root.join("save").join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(&p, data).unwrap();
    savedeck::files::set_mtime(&p, mtime);
}

struct Env {
    _tmp: tempfile::TempDir,
    a: std::path::PathBuf,
    b: std::path::PathBuf,
    pa: Vec<Project>,
    pb: Arc<Mutex<Vec<Project>>>,
    server: SyncServer,
}

fn env() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("A");
    let b = tmp.path().join("B");
    fs::create_dir_all(&a).unwrap();
    fs::create_dir_all(&b).unwrap();
    let pa = vec![project(&a, "Game", "folder")];
    let pb = Arc::new(Mutex::new(vec![project(&b, "game ", "folder")])); // 이름 정규화 확인
    let log: Log = Arc::new(|_| {});
    let server = SyncServer::start(0, pb.clone(), log).unwrap();
    Env { _tmp: tmp, a, b, pa, pb, server }
}

fn sync(e: &Env) -> String {
    let out = Mutex::new(Vec::new());
    let client = PeerClient::new("127.0.0.1", e.server.port).unwrap();
    sync_with_peer(&client, &e.pa, &["Game".to_string()], &|s| out.lock().unwrap().push(s), &mut |_, _, _, _| {}).unwrap();
    out.into_inner().unwrap().join("\n")
}

#[test]
fn send_receive_same_and_backup() {
    let e = env();
    let t = now();
    let big: Vec<u8> = (0..3_000_000u32).map(|i| (i * 7 % 251) as u8).collect();
    write(&e.a, "slot/0.sav", &big, t - 100);
    write(&e.a, "meta.json", b"{}", t - 100);

    assert!(sync(&e).contains("전송 완료"));
    let pb = e.pb.lock().unwrap()[0].clone();
    assert_eq!(scan_project(&e.pa[0]).digest, scan_project(&pb).digest);
    assert_eq!(scan_project(&pb).file_count, 2);

    assert!(sync(&e).contains("동일"));

    write(&e.b, "meta.json", br#"{"v":2}"#, t);
    assert!(sync(&e).contains("수신 완료"));
    assert_eq!(fs::read(e.a.join("save/meta.json")).unwrap(), br#"{"v":2}"#);
    assert!(e.a.join("save/meta.json.bak1").exists());
    assert!(sync(&e).contains("동일"));
}

#[test]
fn conflict_same_mtime() {
    let e = env();
    let t = now() - 50;
    write(&e.a, "x.sav", b"AAA", t);
    write(&e.b, "x.sav", b"BBB", t);
    assert!(sync(&e).contains("충돌"));
    assert_eq!(fs::read(e.a.join("save/x.sav")).unwrap(), b"AAA");
    assert_eq!(fs::read(e.b.join("save/x.sav")).unwrap(), b"BBB");
}

#[test]
fn single_file_target() {
    let mut e = env();
    e.pa = vec![project(&e.a, "Game", "file")];
    *e.pb.lock().unwrap() = vec![project(&e.b, "Game", "file")];
    fs::write(&e.pa[0].save_path, b"hello").unwrap();
    assert!(sync(&e).contains("전송 완료"));
    assert_eq!(fs::read(e.b.join("save.dat")).unwrap(), b"hello");
}

#[test]
fn path_traversal_blocked() {
    let e = env();
    assert!(safe_join(&e.a, "../evil.txt").is_err());
    assert!(safe_join(&e.a, "C:/Windows/evil.txt").is_err());
    assert!(safe_join(&e.a, "ok/sub/file.txt").is_ok());

    let mut s = TcpStream::connect(("127.0.0.1", e.server.port)).unwrap();
    send_msg(&mut s, &json!({"type":"push","game_name":"Game","manifest":{
        "target_type":"folder",
        "files":[{"path":"../evil.txt","size":1,"mtime":0,"sha256":"x"}]}})).unwrap();
    let _ = recv_msg(&mut s);
    use std::io::Write;
    let _ = s.write_all(b"x");
    drop(s);
    std::thread::sleep(Duration::from_millis(500));
    assert!(!e.b.join("evil.txt").exists());
}

#[test]
fn unknown_game_skipped() {
    let e = env();
    e.pb.lock().unwrap().clear();
    assert!(sync(&e).contains("등록되지 않은"));
}

#[test]
fn ignores_backup_files() {
    use savedeck::files::is_ignored;
    assert!(is_ignored("a.sav.bak1"));
    assert!(is_ignored("a.bak"));
    assert!(is_ignored("x.savedeck-tmp"));
    assert!(!is_ignored("baker.sav"));
    assert!(!is_ignored(".bashrc"));
}
