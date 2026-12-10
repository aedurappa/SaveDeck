//! 상대 기기의 요청을 받는 TCP 서버. 등록된 게임 외의 경로는 건드리지 않는다.
use crate::files::{commit_staged, scan_project, Manifest};
use crate::projects::{find_project, Project};
use crate::protocol::{recv_files, recv_msg, send_files, send_msg};
use crate::i18n::t;
use crate::{Log, APP_VERSION};
use anyhow::Result;
use serde_json::json;
use std::io::ErrorKind;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

pub struct SyncServer {
    pub port: u16,
    running: Arc<AtomicBool>,
}

impl SyncServer {
    /// port 가 0 이면 빈 포트를 고른다 (테스트용)
    pub fn start(port: u16, projects: Arc<Mutex<Vec<Project>>>, log: Log) -> Result<Self> {
        let listener = TcpListener::bind(("0.0.0.0", port))?;
        let port = listener.local_addr()?.port();
        listener.set_nonblocking(true)?;
        let running = Arc::new(AtomicBool::new(true));
        let flag = running.clone();
        let log2 = log.clone();
        thread::spawn(move || {
            while flag.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, addr)) => {
                        let p = projects.clone();
                        let l = log2.clone();
                        thread::spawn(move || handle(stream, addr, p, l));
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(100))
                    }
                    Err(_) => thread::sleep(Duration::from_millis(200)),
                }
            }
        });
        log(crate::tf!("서버 시작 (포트 {})", "Server started (port {})", port));
        Ok(Self { port, running })
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::Relaxed);
    }
}

impl Drop for SyncServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn handle(mut s: TcpStream, addr: SocketAddr, projects: Arc<Mutex<Vec<Project>>>, log: Log) {
    let _ = s.set_nonblocking(false);
    let _ = s.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(30)));
    if let Err(e) = handle_inner(&mut s, addr, &projects, &log) {
        log(crate::tf!("서버 오류 ({}): {}", "Server error ({}): {}", addr.ip(), e));
    }
}

fn handle_inner(
    s: &mut TcpStream,
    addr: SocketAddr,
    projects: &Arc<Mutex<Vec<Project>>>,
    log: &Log,
) -> Result<()> {
    let msg = recv_msg(s)?;
    let kind = msg["type"].as_str().unwrap_or("").to_string();
    let projects: Vec<Project> = projects.lock().unwrap().clone();
    let name = msg["game_name"].as_str().unwrap_or("").to_string();

    match kind.as_str() {
        "hello" => send_msg(s, &json!({"type": "hello", "version": APP_VERSION}))?,
        "list" => {
            let games: Vec<Manifest> = projects.iter().map(|p| scan_project(p).summary()).collect();
            send_msg(s, &json!({"type": "list_result", "games": games}))?;
        }
        "pull" => {
            let Some(p) = find_project(&projects, &name) else {
                return send_msg(s, &json!({"type": "error", "message": t("등록되지 않은 게임", "Game not registered")}));
            };
            let manifest = scan_project(p);
            send_msg(s, &json!({"type": "files", "manifest": manifest}))?;
            send_files(s, p, &manifest.files, &mut |_, _| {})?;
            log(crate::tf!("{} 에게 전송: {}", "Sent to {}: {}", addr.ip(), p.game_name));
        }
        "push" => {
            let Some(p) = find_project(&projects, &name) else {
                return send_msg(s, &json!({"type": "error", "message": t("등록되지 않은 게임", "Game not registered")}));
            };
            let manifest: Manifest = serde_json::from_value(msg["manifest"].clone())?;
            if manifest.target_type != p.target_type {
                return send_msg(s, &json!({"type": "error", "message": t("타입 불일치", "Type mismatch")}));
            }
            send_msg(s, &json!({"type": "ready"}))?;
            let staged = recv_files(s, p, &manifest.files, &mut |_, _| {})?;
            let changed = commit_staged(staged, p.max_backups)?;
            send_msg(s, &json!({"type": "ok", "changed": changed}))?;
            log(crate::tf!("{} 로부터 수신: {} ({}개 파일)", "Received from {}: {} ({} files)", addr.ip(), p.game_name, changed));
        }
        _ => send_msg(s, &json!({"type": "error", "message": t("알 수 없는 요청", "Unknown request")}))?,
    }
    Ok(())
}
