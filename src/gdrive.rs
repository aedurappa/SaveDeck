//! 실제 구글 드라이브 연결: OAuth(브라우저 승인, PKCE) + Drive REST API.
//! 권한은 drive.file (이 앱이 만든 파일과 폴더에만 접근).
use crate::cloud::{DriveApi, Node, Props, FOLDER_MIME, FOLDER_NAME};
use crate::config::{load_settings, token_file};
use crate::i18n::t;
use anyhow::{anyhow, bail, Result};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rand::RngCore;
use reqwest::blocking::{Client, RequestBuilder, Response};
use reqwest::Url;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::time::{Duration, Instant};

const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const API: &str = "https://www.googleapis.com/drive/v3";
const UPLOAD: &str = "https://www.googleapis.com/upload/drive/v3";
const SCOPE: &str = "https://www.googleapis.com/auth/drive.file";

pub struct GoogleDrive {
    http: Client,
    token: Option<(String, Instant)>,
    folder_id: Option<String>,
}

impl Default for GoogleDrive {
    fn default() -> Self {
        Self::new()
    }
}

fn rand_token(n: usize) -> String {
    let mut b = vec![0u8; n];
    rand::thread_rng().fill_bytes(&mut b);
    URL_SAFE_NO_PAD.encode(b)
}

fn read_refresh() -> Option<String> {
    let s = fs::read_to_string(token_file()).ok()?;
    let v: Value = serde_json::from_str(&s).ok()?;
    v["refresh_token"].as_str().filter(|t| !t.is_empty()).map(String::from)
}

fn check(resp: Response) -> Result<Response> {
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let text = resp.text().unwrap_or_default();
    let msg = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| v["error"]["message"].as_str().map(String::from))
        .unwrap_or_else(|| text.chars().take(200).collect());
    bail!(crate::tf!("드라이브 오류 {}: {}", "Drive error {}: {}", status.as_u16(), msg))
}

fn node_from(v: &Value) -> Node {
    let props = v["appProperties"]
        .as_object()
        .map(|o| {
            o.iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap_or("").to_string()))
                .collect()
        })
        .unwrap_or_default();
    Node {
        id: v["id"].as_str().unwrap_or("").to_string(),
        name: v["name"].as_str().unwrap_or("").to_string(),
        is_folder: v["mimeType"] == FOLDER_MIME,
        size: v["size"].as_str().and_then(|s| s.parse().ok()).unwrap_or(0),
        props,
    }
}

const DONE_PAGE: &str = "<html><body style='font-family:sans-serif;background:#111;color:#eee;text-align:center;padding-top:80px'><h2>SaveDeck</h2><p>로그인 완료. 이 창을 닫고 SaveDeck으로 돌아가십시오.</p><p>Signed in. You can close this window and return to SaveDeck.</p></body></html>";

impl GoogleDrive {
    pub fn new() -> Self {
        let http = Client::builder()
            .timeout(Duration::from_secs(300))
            .build()
            .expect("http client");
        Self { http, token: None, folder_id: None }
    }

    pub fn has_client() -> bool {
        let s = load_settings();
        !s.gdrive_client_id.trim().is_empty() && !s.gdrive_client_secret.trim().is_empty()
    }

    pub fn is_logged_in() -> bool {
        read_refresh().is_some()
    }

    pub fn logout(&mut self) {
        let _ = fs::remove_file(token_file());
        self.token = None;
        self.folder_id = None;
    }

    /// 브라우저에서 구글 승인을 한 번 받는다 (블로킹, 최대 3분)
    pub fn login(&mut self, open_browser: &dyn Fn(&str)) -> Result<()> {
        let s = load_settings();
        let cid = s.gdrive_client_id.trim().to_string();
        let secret = s.gdrive_client_secret.trim().to_string();
        if cid.is_empty() || secret.is_empty() {
            bail!(t("클라이언트 ID와 보안 비밀번호가 설정되지 않았습니다.", "Client ID and client secret are not set."));
        }
        let verifier = rand_token(64);
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let state = rand_token(16);

        let listener = TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        let redirect = format!("http://127.0.0.1:{}", listener.local_addr()?.port());
        let url = Url::parse_with_params(
            AUTH_URL,
            &[
                ("client_id", cid.as_str()),
                ("redirect_uri", redirect.as_str()),
                ("response_type", "code"),
                ("scope", SCOPE),
                ("access_type", "offline"),
                ("prompt", "consent"),
                ("state", state.as_str()),
                ("code_challenge", challenge.as_str()),
                ("code_challenge_method", "S256"),
            ],
        )?;
        open_browser(url.as_str());

        let deadline = Instant::now() + Duration::from_secs(180);
        let params: HashMap<String, String> = loop {
            if Instant::now() > deadline {
                bail!(t("로그인 시간이 초과되었습니다.", "Sign-in timed out."));
            }
            match listener.accept() {
                Ok((mut stream, _)) => {
                    stream.set_nonblocking(false)?;
                    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
                    let mut buf = vec![0u8; 8192];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
                    let path = req
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/")
                        .to_string();
                    let u = Url::parse(&format!("http://127.0.0.1{path}"))?;
                    let q: HashMap<String, String> = u.query_pairs().into_owned().collect();
                    if !q.contains_key("code") && !q.contains_key("error") {
                        let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                        continue;
                    }
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        DONE_PAGE.len(),
                        DONE_PAGE
                    );
                    let _ = stream.write_all(resp.as_bytes());
                    break q;
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(100)),
                Err(e) => return Err(e.into()),
            }
        };

        if let Some(err) = params.get("error") {
            bail!(crate::tf!("로그인이 거부되었습니다: {}", "Sign-in was denied: {}", err));
        }
        if params.get("state") != Some(&state) {
            bail!(t("잘못된 로그인 응답입니다.", "Invalid sign-in response."));
        }
        let code = params.get("code").cloned().unwrap_or_default();
        let resp = self
            .http
            .post(TOKEN_URL)
            .form(&[
                ("client_id", cid.as_str()),
                ("client_secret", secret.as_str()),
                ("code", code.as_str()),
                ("code_verifier", verifier.as_str()),
                ("redirect_uri", redirect.as_str()),
                ("grant_type", "authorization_code"),
            ])
            .send()?;
        let ok = resp.status().is_success();
        let v: Value = resp.json().unwrap_or(Value::Null);
        let Some(refresh) = v["refresh_token"].as_str().filter(|_| ok) else {
            let why = v["error_description"].as_str().map(String::from).unwrap_or_else(|| v.to_string());
            bail!(crate::tf!("토큰 발급 실패: {}", "Failed to get a token: {}", why));
        };
        fs::write(token_file(), json!({"refresh_token": refresh}).to_string())?;
        let exp = v["expires_in"].as_u64().unwrap_or(3600).saturating_sub(60);
        self.token = Some((v["access_token"].as_str().unwrap_or("").to_string(), Instant::now() + Duration::from_secs(exp)));
        self.folder_id = None;
        Ok(())
    }

    fn access_token(&mut self) -> Result<String> {
        if let Some((t, exp)) = &self.token {
            if Instant::now() < *exp && !t.is_empty() {
                return Ok(t.clone());
            }
        }
        let refresh = read_refresh().ok_or_else(|| anyhow!(t("구글 로그인이 필요합니다.", "Google sign-in is required.")))?;
        let s = load_settings();
        let resp = self
            .http
            .post(TOKEN_URL)
            .form(&[
                ("client_id", s.gdrive_client_id.trim()),
                ("client_secret", s.gdrive_client_secret.trim()),
                ("refresh_token", refresh.as_str()),
                ("grant_type", "refresh_token"),
            ])
            .send()?;
        let ok = resp.status().is_success();
        let v: Value = resp.json().unwrap_or(Value::Null);
        let Some(tok) = v["access_token"].as_str().filter(|_| ok) else {
            let why = v["error_description"].as_str().map(String::from).unwrap_or_else(|| v.to_string());
            bail!(crate::tf!("로그인 정보 갱신 실패: {} (다시 로그인하십시오)", "Failed to refresh sign-in: {} (please sign in again)", why));
        };
        let exp = v["expires_in"].as_u64().unwrap_or(3600).saturating_sub(60);
        self.token = Some((tok.to_string(), Instant::now() + Duration::from_secs(exp)));
        Ok(tok.to_string())
    }

    fn send(&mut self, build: impl FnOnce(&Client, &str) -> RequestBuilder) -> Result<Response> {
        let tok = self.access_token()?;
        let resp = build(&self.http, &tok).send()?;
        check(resp)
    }

    fn multipart(meta: &Value, data: &[u8]) -> (String, Vec<u8>) {
        let boundary = format!("savedeck{}", hex::encode(rand_token(8)));
        let mut body = format!(
            "--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{meta}\r\n--{boundary}\r\nContent-Type: application/octet-stream\r\n\r\n"
        )
        .into_bytes();
        body.extend_from_slice(data);
        body.extend_from_slice(format!("\r\n--{boundary}--").as_bytes());
        (format!("multipart/related; boundary={boundary}"), body)
    }
}

impl DriveApi for GoogleDrive {
    fn root_folder(&mut self) -> Result<String> {
        if let Some(id) = &self.folder_id {
            return Ok(id.clone());
        }
        let q = format!("name='{FOLDER_NAME}' and mimeType='{FOLDER_MIME}' and trashed=false");
        let v: Value = self
            .send(|c, t| c.get(format!("{API}/files")).bearer_auth(t).query(&[("q", q.as_str()), ("fields", "files(id)")]))?
            .json()?;
        let id = match v["files"].get(0).and_then(|f| f["id"].as_str()) {
            Some(id) => id.to_string(),
            None => self.create_folder(FOLDER_NAME, None, &Props::new())?,
        };
        self.folder_id = Some(id.clone());
        Ok(id)
    }

    fn children(&mut self, parent: &str, only_folders: bool) -> Result<Vec<Node>> {
        let mut q = format!("'{parent}' in parents and trashed=false");
        if only_folders {
            q.push_str(&format!(" and mimeType='{FOLDER_MIME}'"));
        }
        let mut out = Vec::new();
        let mut page: Option<String> = None;
        loop {
            let mut params = vec![
                ("q".to_string(), q.clone()),
                ("fields".to_string(), "nextPageToken,files(id,name,mimeType,size,appProperties)".to_string()),
                ("pageSize".to_string(), "1000".to_string()),
            ];
            if let Some(p) = &page {
                params.push(("pageToken".to_string(), p.clone()));
            }
            let v: Value = self
                .send(|c, t| c.get(format!("{API}/files")).bearer_auth(t).query(&params))?
                .json()?;
            if let Some(arr) = v["files"].as_array() {
                out.extend(arr.iter().map(node_from));
            }
            match v["nextPageToken"].as_str() {
                Some(p) => page = Some(p.to_string()),
                None => return Ok(out),
            }
        }
    }

    fn create_folder(&mut self, name: &str, parent: Option<&str>, props: &Props) -> Result<String> {
        let mut body = json!({"name": name, "mimeType": FOLDER_MIME});
        if let Some(p) = parent {
            body["parents"] = json!([p]);
        }
        if !props.is_empty() {
            body["appProperties"] = json!(props);
        }
        let v: Value = self
            .send(|c, t| c.post(format!("{API}/files")).bearer_auth(t).query(&[("fields", "id")]).json(&body))?
            .json()?;
        v["id"].as_str().map(String::from).ok_or_else(|| anyhow!(t("폴더 생성 실패", "Failed to create folder")))
    }

    fn upload_file(&mut self, local: &Path, name: &str, parent: &str, existing: Option<&str>, props: &Props) -> Result<String> {
        let data = fs::read(local)?;
        let mut meta = json!({"name": name, "appProperties": props});
        if existing.is_none() {
            meta["parents"] = json!([parent]);
        }
        let (ctype, body) = Self::multipart(&meta, &data);
        let v: Value = self
            .send(|c, t| {
                let rb = match existing {
                    Some(id) => c.patch(format!("{UPLOAD}/files/{id}")),
                    None => c.post(format!("{UPLOAD}/files")),
                };
                rb.bearer_auth(t)
                    .query(&[("uploadType", "multipart"), ("fields", "id")])
                    .header("Content-Type", ctype)
                    .body(body)
            })?
            .json()?;
        v["id"].as_str().map(String::from).ok_or_else(|| anyhow!(t("업로드 실패", "Upload failed")))
    }

    fn open_download(&mut self, id: &str) -> Result<Box<dyn Read>> {
        let resp = self.send(|c, t| c.get(format!("{API}/files/{id}")).bearer_auth(t).query(&[("alt", "media")]))?;
        Ok(Box::new(resp))
    }

    fn delete(&mut self, id: &str) -> Result<()> {
        self.send(|c, t| c.delete(format!("{API}/files/{id}")).bearer_auth(t))?;
        Ok(())
    }

    fn set_props(&mut self, id: &str, props: &Props) -> Result<()> {
        let body = json!({"appProperties": props});
        self.send(|c, t| c.patch(format!("{API}/files/{id}")).bearer_auth(t).json(&body))?;
        Ok(())
    }
}
