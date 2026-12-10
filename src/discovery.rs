//! 같은 네트워크의 SaveDeck 기기를 UDP 브로드캐스트로 찾는다 (여러 대, 파이썬 v2 와 호환).
use crate::config::DISCOVERY_PORT;
use rand::RngCore;
use serde_json::{json, Value};
use socket2::{Domain, Protocol, Socket, Type};
use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const BEACON_INTERVAL: Duration = Duration::from_secs(3);
const PEER_TIMEOUT: Duration = Duration::from_secs(12);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peer {
    pub ip: String,
    pub name: String,
    pub port: u16,
}

pub struct Discovery {
    peers: Arc<Mutex<Vec<Peer>>>,
    running: Arc<AtomicBool>,
}

fn broadcast_targets() -> Vec<Ipv4Addr> {
    let mut out = vec![Ipv4Addr::BROADCAST];
    if let Ok(ifaces) = if_addrs::get_if_addrs() {
        for iface in ifaces {
            if iface.is_loopback() {
                continue;
            }
            if let if_addrs::IfAddr::V4(v4) = iface.addr {
                let b = v4.broadcast.unwrap_or_else(|| {
                    let o = v4.ip.octets();
                    Ipv4Addr::new(o[0], o[1], o[2], 255)
                });
                if !out.contains(&b) {
                    out.push(b);
                }
            }
        }
    }
    out
}

fn listen_socket(port: u16) -> std::io::Result<UdpSocket> {
    let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    sock.set_reuse_address(true)?;
    sock.bind(&SocketAddr::from(([0, 0, 0, 0], port)).into())?;
    let udp: UdpSocket = sock.into();
    udp.set_read_timeout(Some(Duration::from_secs(1)))?;
    Ok(udp)
}

impl Discovery {
    pub fn start(tcp_port: u16) -> Self {
        Self::start_on(DISCOVERY_PORT, tcp_port)
    }

    pub fn start_on(disc_port: u16, tcp_port: u16) -> Self {
        let mut id = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut id);
        let id = hex::encode(id);
        let peers = Arc::new(Mutex::new(Vec::new()));
        let running = Arc::new(AtomicBool::new(true));

        // 알림 보내기
        {
            let running = running.clone();
            let id = id.clone();
            thread::spawn(move || {
                let Ok(sock) = UdpSocket::bind("0.0.0.0:0") else { return };
                let _ = sock.set_broadcast(true);
                let payload = json!({
                    "app": "SaveDeck",
                    "id": id,
                    "name": gethostname::gethostname().to_string_lossy(),
                    "port": tcp_port,
                })
                .to_string();
                while running.load(Ordering::Relaxed) {
                    for t in broadcast_targets() {
                        let _ = sock.send_to(payload.as_bytes(), (t, disc_port));
                    }
                    thread::sleep(BEACON_INTERVAL);
                }
            });
        }

        // 듣기
        {
            let running = running.clone();
            let peers = peers.clone();
            thread::spawn(move || {
                let Ok(sock) = listen_socket(disc_port) else { return };
                let mut seen: HashMap<String, (Peer, Instant)> = HashMap::new();
                let mut buf = [0u8; 2048];
                while running.load(Ordering::Relaxed) {
                    if let Ok((n, addr)) = sock.recv_from(&mut buf) {
                        if let Ok(v) = serde_json::from_slice::<Value>(&buf[..n]) {
                            let other = v["id"].as_str().unwrap_or("");
                            if v["app"] == "SaveDeck" && !other.is_empty() && other != id {
                                let ip = addr.ip().to_string();
                                let peer = Peer {
                                    name: v["name"].as_str().unwrap_or(&ip).to_string(),
                                    port: v["port"].as_u64().unwrap_or(0) as u16,
                                    ip,
                                };
                                seen.insert(other.to_string(), (peer, Instant::now()));
                            }
                        }
                    }
                    seen.retain(|_, (_, t)| t.elapsed() < PEER_TIMEOUT);
                    let mut list: Vec<Peer> = seen.values().map(|(p, _)| p.clone()).collect();
                    list.sort_by(|a, b| (&a.ip, a.port).cmp(&(&b.ip, b.port)));
                    *peers.lock().unwrap() = list;
                }
            });
        }

        Self { peers, running }
    }

    pub fn peers(&self) -> Vec<Peer> {
        self.peers.lock().unwrap().clone()
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::Relaxed);
    }
}

impl Drop for Discovery {
    fn drop(&mut self) {
        self.stop();
    }
}
