//! 상대 기기에 접속해 동기화를 실행한다.
use crate::files::{commit_staged, scan_project, Manifest};
use crate::projects::{normalize, Project};
use crate::protocol::{recv_files, recv_msg, send_files, send_msg};
use crate::i18n::t;
use crate::sync_logic::{determine_action, Action};
use anyhow::{anyhow, bail, Result};
use serde_json::json;
use std::collections::HashMap;
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

pub struct PeerClient {
    addr: SocketAddr,
}

impl PeerClient {
    pub fn new(ip: &str, port: u16) -> Result<Self> {
        let addr = format!("{ip}:{port}")
            .parse()
            .map_err(|_| anyhow!(crate::tf!("잘못된 주소: {}:{}", "Invalid address: {}:{}", ip, port)))?;
        Ok(Self { addr })
    }

    fn connect(&self) -> Result<TcpStream> {
        let s = TcpStream::connect_timeout(&self.addr, Duration::from_secs(5))?;
        s.set_read_timeout(Some(Duration::from_secs(30)))?;
        s.set_write_timeout(Some(Duration::from_secs(30)))?;
        Ok(s)
    }

    pub fn list_games(&self) -> Result<Vec<Manifest>> {
        let mut s = self.connect()?;
        send_msg(&mut s, &json!({"type": "list"}))?;
        let resp = recv_msg(&mut s)?;
        Ok(serde_json::from_value(resp["games"].clone())?)
    }

    pub fn pull(&self, remote_name: &str, project: &Project, progress: &mut dyn FnMut(u64, u64)) -> Result<usize> {
        let mut s = self.connect()?;
        send_msg(&mut s, &json!({"type": "pull", "game_name": remote_name}))?;
        let head = recv_msg(&mut s)?;
        if head["type"] != "files" {
            bail!("{}", head["message"].as_str().unwrap_or(t("요청 실패", "Request failed")));
        }
        let manifest: Manifest = serde_json::from_value(head["manifest"].clone())?;
        let staged = recv_files(&mut s, project, &manifest.files, progress)?;
        commit_staged(staged, project.max_backups)
    }

    pub fn push(
        &self,
        remote_name: &str,
        project: &Project,
        manifest: &Manifest,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<usize> {
        let mut s = self.connect()?;
        send_msg(&mut s, &json!({"type": "push", "game_name": remote_name, "manifest": manifest}))?;
        let head = recv_msg(&mut s)?;
        if head["type"] != "ready" {
            bail!("{}", head["message"].as_str().unwrap_or(t("상대가 거부함", "Rejected by the other device")));
        }
        send_files(&mut s, project, &manifest.files, progress)?;
        let done = recv_msg(&mut s)?;
        if done["type"] != "ok" {
            bail!("{}", done["message"].as_str().unwrap_or(t("상대 저장 실패", "The other device failed to save")));
        }
        Ok(done["changed"].as_u64().unwrap_or(0) as usize)
    }
}

/// names 에 해당하는 게임들을 상대와 동기화. progress(index, total, done_bytes, total_bytes)
pub fn sync_with_peer(
    client: &PeerClient,
    projects: &[Project],
    names: &[String],
    log: &dyn Fn(String),
    progress: &mut dyn FnMut(usize, usize, u64, u64),
) -> Result<()> {
    let remote: HashMap<String, Manifest> = client
        .list_games()?
        .into_iter()
        .map(|g| (normalize(&g.game_name), g))
        .collect();
    let selected: Vec<&Project> = projects.iter().filter(|p| names.contains(&p.game_name)).collect();
    let total = selected.len();

    for (idx, p) in selected.iter().enumerate() {
        progress(idx, total, 0, 0);
        let name = &p.game_name;
        let Some(r) = remote.get(&normalize(name)) else {
            log(crate::tf!("[{}] 상대에 등록되지 않은 게임 - 건너뜀", "[{}] Not registered on the other device - skipped", name));
            continue;
        };
        let m = scan_project(p);
        let action = determine_action(&m, r);
        log(format!("[{name}] {}", action.text()));

        let mut cb = |d: u64, s: u64| progress(idx, total, d, s);
        let result = match action {
            Action::Send => client
                .push(&r.game_name, p, &m, &mut cb)
                .map(|n| Some(crate::tf!("[{}] 전송 완료 (상대에서 {}개 파일 갱신)", "[{}] Sent ({} files updated on the other device)", name, n))),
            Action::Receive => client
                .pull(&r.game_name, p, &mut cb)
                .map(|n| Some(crate::tf!("[{}] 수신 완료 ({}개 파일 갱신)", "[{}] Received ({} files updated)", name, n))),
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
