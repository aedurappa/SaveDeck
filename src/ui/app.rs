//! SaveDeck 메인 화면.
use super::browser::{BrowserResult, FileBrowser};
use super::theme::*;
use eframe::egui::{self, vec2, Align, Align2, Layout, RichText, Sense, Stroke};
use savedeck::client::{sync_with_peer, PeerClient};
use savedeck::cloud::{delete_game, sync_with_cloud};
use savedeck::config::{load_settings, save_settings, TCP_PORT};
use savedeck::discovery::{Discovery, Peer};
use savedeck::files::{quick_stats, QuickStats};
use savedeck::gdrive::GoogleDrive;
use savedeck::i18n::{is_en, set_english, system_prefers_english, t};
use savedeck::tf;
use savedeck::projects::{load_projects, normalize, save_projects, Project};
use savedeck::server::SyncServer;
use savedeck::update::{self as upd, Release};
use savedeck::{Log, APP_AUTHOR, APP_NAME, APP_VERSION};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;

const SYNC_CARD_H: f32 = 150.0;
const GUIDE_KO: &str = "https://github.com/aedurappa/SaveDeck/blob/main/GOOGLE_DRIVE_SETUP.ko.md";
const GUIDE_EN: &str = "https://github.com/aedurappa/SaveDeck/blob/main/GOOGLE_DRIVE_SETUP.md";

enum Ev {
    Log(String),
    Progress(usize, usize, u64, u64),
    SyncDone,
    LoginDone(Result<(), String>),
    CloudDeleteDone(Result<usize, String>),
    UpdateChecked(Result<Option<Release>, String>),
    UpdateProgress(u64, u64),
    UpdateInstalled(Result<PathBuf, String>),
}

/// 업데이트 창의 상태
enum Upd {
    Checking,
    Latest,
    Error(String),
    Available(Release),
    Downloading(Release, f32),
    Installed(Release, PathBuf),
}

enum Act {
    Select(usize),
    Add,
    Edit,
    Delete,
    OpenFolder,
    Sync { cloud: bool, all: bool },
    CloudDelete,
    OpenDrive,
    Language(bool),
    About,
    CheckUpdate,
}

struct GameForm {
    editing: Option<usize>,
    name: String,
    path: String,
    last_path: String,
    ttype: String,
    backups: u32,
    error: String,
}

struct DriveForm {
    client_id: String,
    secret: String,
    status: String,
    busy: bool,
}

enum Confirm {
    DeleteGame(usize),
    CloudDelete(String),
}

pub struct SaveDeckApp {
    ctx: egui::Context,
    projects: Vec<Project>,
    shared: Arc<Mutex<Vec<Project>>>,
    selected: Option<usize>,
    stats: Option<(usize, QuickStats)>,
    discovery: Discovery,
    peers: Vec<Peer>,
    peer_sel: Option<(String, u16)>,
    _server: Option<SyncServer>,
    drive: Arc<Mutex<GoogleDrive>>,
    tx: mpsc::Sender<Ev>,
    rx: mpsc::Receiver<Ev>,
    logs: Vec<(String, String)>,
    busy: bool,
    progress: f32,
    logged_in: bool,
    has_client: bool,
    game_form: Option<GameForm>,
    drive_form: Option<DriveForm>,
    browser: Option<FileBrowser>,
    confirm: Option<Confirm>,
    about: bool,
    update: Option<Upd>,
    /// 리눅스 한글 입력: 지금 입력칸에 들어가 있는 조합 중 글자 수 (raw_input_hook)
    #[cfg_attr(windows, allow(dead_code))]
    ime: ImeFix,
}

fn now_hms() -> String {
    chrono::Local::now().format("%H:%M:%S").to_string()
}

fn fmt_size(n: u64) -> String {
    let mut v = n as f64;
    for unit in ["B", "KB", "MB", "GB"] {
        if v < 1024.0 || unit == "GB" {
            return if unit == "B" { format!("{n} B") } else { format!("{v:.1} {unit}") };
        }
        v /= 1024.0;
    }
    unreachable!()
}

fn fmt_time(secs: i64) -> String {
    chrono::DateTime::from_timestamp(secs, 0)
        .map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string())
        .unwrap_or_else(|| "-".into())
}

/// 화면 배치가 맞춰진 크기 (논리 단위)
const DESIGN_W: f32 = 1200.0;
const DESIGN_H: f32 = 720.0;

/// 시스템 배율이 커서(스팀덱 게임 모드 등) 창이 배치 크기보다 작게 잡히면 배율을 줄여 맞춘다.
/// 실제 화면 1픽셀보다 작게(배율 1 미만) 줄이지는 않는다. 배율이 1인 PC는 그대로다.
fn fit_scale(ctx: &egui::Context, size_points: egui::Vec2) {
    let native = ctx.native_pixels_per_point().unwrap_or(1.0);
    if native <= 1.0 {
        if ctx.zoom_factor() != 1.0 {
            ctx.set_zoom_factor(1.0);
        }
        return;
    }
    let ppp = ctx.pixels_per_point();
    let phys = size_points * ppp; // 실제 픽셀 크기
    let fit = (phys.x / DESIGN_W).min(phys.y / DESIGN_H); // 배치가 다 들어가는 최대 배율
    let want_ppp = fit.clamp(1.0, native);
    let zoom = ((want_ppp / native) * 100.0).round() / 100.0;
    if (ctx.zoom_factor() - zoom).abs() > 0.01 {
        ctx.set_zoom_factor(zoom);
    }
}

fn open_path(p: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    std::process::Command::new("explorer").arg(p).spawn()?;
    #[cfg(not(windows))]
    std::process::Command::new("xdg-open").arg(p).spawn()?;
    Ok(())
}

impl SaveDeckApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let ctx = cc.egui_ctx.clone();
        // 저장된 언어, 없으면 운영체제 언어
        let lang = load_settings().language;
        set_english(match lang.as_str() {
            "en" => true,
            "ko" => false,
            _ => system_prefers_english(),
        });
        apply(&ctx);
        super::titlebar::dark(cc);
        let font_msg = super::fonts::install(&ctx);

        let (tx, rx) = mpsc::channel();
        let log: Log = {
            let tx = tx.clone();
            let ctx = ctx.clone();
            Arc::new(move |s: String| {
                let _ = tx.send(Ev::Log(s));
                ctx.request_repaint();
            })
        };
        log(font_msg);

        let projects = load_projects();
        let shared = Arc::new(Mutex::new(projects.clone()));
        let server = match SyncServer::start(TCP_PORT, shared.clone(), log.clone()) {
            Ok(s) => Some(s),
            Err(e) => {
                log(tf!("서버 시작 실패 (포트 {} 사용 중?): {}", "Failed to start server (port {} in use?): {}", TCP_PORT, e));
                None
            }
        };
        let port = server.as_ref().map(|s| s.port).unwrap_or(TCP_PORT);

        let mut app = Self {
            selected: if projects.is_empty() { None } else { Some(0) },
            projects,
            shared,
            stats: None,
            discovery: Discovery::start(port),
            peers: Vec::new(),
            peer_sel: None,
            _server: server,
            drive: Arc::new(Mutex::new(GoogleDrive::new())),
            tx,
            rx,
            logs: Vec::new(),
            busy: false,
            progress: 0.0,
            logged_in: GoogleDrive::is_logged_in(),
            has_client: GoogleDrive::has_client(),
            game_form: None,
            drive_form: None,
            browser: None,
            confirm: None,
            about: false,
            update: None,
            ime: Default::default(),
            ctx,
        };
        #[cfg(feature = "inputlog")]
        {
            use std::io::Write;
            let path = savedeck::config::app_dir().join("input_log.txt");
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
                let _ = writeln!(f, "==== SaveDeck {} input log start {}", savedeck::APP_VERSION, chrono::Local::now());
                for k in ["XDG_SESSION_TYPE", "WAYLAND_DISPLAY", "DISPLAY", "XMODIFIERS", "GTK_IM_MODULE", "QT_IM_MODULE", "SDL_IM_MODULE", "LANG", "WINIT_UNIX_BACKEND"] {
                    let _ = writeln!(f, "env {k}={}", std::env::var(k).unwrap_or_default());
                }
            }
            app.log(format!("입력 기록 중: {}", path.display()));
        }
        // 화면 확인용: SAVEDECK_OPEN=about / update / add 로 시작하면 해당 창을 연다
        match std::env::var("SAVEDECK_OPEN").as_deref() {
            Ok("about") => app.about = true,
            Ok("update") => app.check_update(),
            Ok("add") => app.apply(Act::Add),
            _ => {}
        }
        app
    }

    fn log(&mut self, s: impl Into<String>) {
        self.logs.push((now_hms(), s.into()));
        if self.logs.len() > 2000 {
            self.logs.drain(..500);
        }
    }

    fn sender(&self) -> impl Fn(Ev) + Send + Clone + 'static {
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        move |e| {
            let _ = tx.send(e);
            ctx.request_repaint();
        }
    }

    fn drain(&mut self) {
        while let Ok(e) = self.rx.try_recv() {
            match e {
                Ev::Log(s) => self.log(s),
                Ev::Progress(i, t, d, s) => {
                    if t > 0 {
                        let frac = if s > 0 { d as f32 / s as f32 } else { 0.0 };
                        self.progress = ((i as f32 + frac) / t as f32).clamp(0.0, 1.0);
                    }
                }
                Ev::SyncDone => {
                    self.busy = false;
                    self.progress = 1.0;
                    self.stats = None;
                    self.log(t("동기화 종료", "Sync finished"));
                    self.refresh_cloud();
                }
                Ev::LoginDone(r) => {
                    self.refresh_cloud();
                    if let Some(f) = self.drive_form.as_mut() {
                        f.busy = false;
                        f.status = match &r {
                            Ok(()) => t("로그인되었습니다.", "Signed in.").into(),
                            Err(e) => tf!("로그인 실패: {}", "Sign-in failed: {}", e),
                        };
                    }
                    match r {
                        Ok(()) => self.log(t("구글 드라이브 로그인 완료", "Google Drive sign-in complete")),
                        Err(e) => self.log(tf!("구글 드라이브 로그인 실패: {}", "Google Drive sign-in failed: {}", e)),
                    }
                }
                Ev::CloudDeleteDone(r) => {
                    self.busy = false;
                    match r {
                        Ok(0) => self.log(t("클라우드에 해당 게임이 없습니다.", "This game is not in the cloud.")),
                        Ok(_) => self.log(t("클라우드에서 삭제 완료", "Deleted from the cloud")),
                        Err(e) => self.log(tf!("클라우드 삭제 실패: {}", "Failed to delete from the cloud: {}", e)),
                    }
                }
                Ev::UpdateChecked(r) => {
                    self.update = Some(match r {
                        Ok(Some(rel)) => Upd::Available(rel),
                        Ok(None) => Upd::Latest,
                        Err(e) => Upd::Error(e),
                    });
                }
                Ev::UpdateProgress(got, total) => {
                    if let Some(Upd::Downloading(_, p)) = self.update.as_mut() {
                        *p = if total > 0 { (got as f32 / total as f32).clamp(0.0, 1.0) } else { 0.0 };
                    }
                }
                Ev::UpdateInstalled(r) => {
                    let rel = match self.update.take() {
                        Some(Upd::Downloading(rel, _)) | Some(Upd::Available(rel)) => Some(rel),
                        _ => None,
                    };
                    self.update = Some(match (r, rel) {
                        (Ok(path), Some(rel)) => {
                            self.log(tf!("SaveDeck {} 업데이트 완료", "Updated to SaveDeck {}", rel.version));
                            Upd::Installed(rel, path)
                        }
                        (Err(e), _) => {
                            self.log(tf!("업데이트 실패: {}", "Update failed: {}", e));
                            Upd::Error(e)
                        }
                        (Ok(_), None) => Upd::Latest,
                    });
                }
            }
        }
    }

    fn refresh_cloud(&mut self) {
        self.logged_in = GoogleDrive::is_logged_in();
        self.has_client = GoogleDrive::has_client();
    }

    fn persist(&mut self) {
        if let Err(e) = save_projects(&self.projects) {
            self.log(tf!("게임 목록 저장 실패: {}", "Failed to save the game list: {}", e));
        }
        *self.shared.lock().unwrap() = self.projects.clone();
        self.stats = None;
    }

    fn current_stats(&mut self) -> Option<QuickStats> {
        let i = self.selected?;
        let p = self.projects.get(i)?;
        if self.stats.map(|(idx, _)| idx) != Some(i) {
            self.stats = Some((i, quick_stats(p)));
        }
        self.stats.map(|(_, s)| s)
    }

    // ---------------- 그리기 ----------------
    fn draw_header(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(RichText::new(APP_NAME).size(24.0).strong());
                ui.label(RichText::new(t("스팀 클라우드가 없는 게임의 세이브를 어디서든 이어서", "Continue your saves anywhere, for games without Steam Cloud")).size(13.0).color(MUTED));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (text, color, border) = if self.logged_in {
                    (t("구글 드라이브: 연결됨", "Google Drive: connected"), GREEN, GREEN_DIM)
                } else if self.has_client {
                    (t("구글 드라이브: 로그인 필요", "Google Drive: sign-in needed"), YELLOW, YELLOW_DIM)
                } else {
                    (t("구글 드라이브: 설정 필요", "Google Drive: not set up"), MUTED, BORDER)
                };
                chip(ui, text, color, border);
                if button(ui, t("구글 드라이브 연결", "Connect Google Drive"), Kind::Normal, true) {
                    acts.push(Act::OpenDrive);
                }
                if self.peers.is_empty() {
                    chip(ui, t("P2P: 상대 찾는 중", "P2P: searching"), MUTED, BORDER);
                } else {
                    chip(ui, &tf!("P2P: {}대 발견", "P2P: {} found", self.peers.len()), GREEN, GREEN_DIM);
                }
                ui.add_space(8.0);
                if button(ui, t("정보", "About"), Kind::Normal, true) {
                    acts.push(Act::About);
                }
                if button(ui, t("업데이트", "Update"), Kind::Normal, !matches!(self.update, Some(Upd::Checking | Upd::Downloading(..)))) {
                    acts.push(Act::CheckUpdate);
                }
                // 언어 전환 (오른쪽에서 왼쪽 순서라 English 를 먼저 넣는다)
                ui.add_space(8.0);
                let en = is_en();
                if button(ui, "English", if en { Kind::Primary } else { Kind::Normal }, true) && !en {
                    acts.push(Act::Language(true));
                }
                if button(ui, "한국어", if en { Kind::Normal } else { Kind::Primary }, true) && en {
                    acts.push(Act::Language(false));
                }
            });
        });
    }

    fn draw_games(&mut self, ui: &mut egui::Ui, height: f32, acts: &mut Vec<Act>) {
        card_fixed(ui, t("게임 목록", "Games"), height, |ui| {
            let gap = ui.spacing().item_spacing.y;
            let list_h = (ui.available_height() - H - gap).max(40.0);
            ui.push_id("games", |ui| {
                egui::ScrollArea::vertical().max_height(list_h).auto_shrink([false, false]).show(ui, |ui| {
                    if self.projects.is_empty() {
                        ui.label(RichText::new(t("등록된 게임이 없습니다. [+ 추가]를 눌러 게임을 등록하십시오.", "No games yet. Click [+ Add] to register a game.")).color(MUTED));
                    }
                    let w = ui.available_width();
                    for (i, p) in self.projects.iter().enumerate() {
                        let (rect, resp) = ui.allocate_exact_size(vec2(w, 38.0), Sense::click());
                        let sel = self.selected == Some(i);
                        let fill = if sel { SEL_BG } else if resp.hovered() { HOVER } else { CARD_ALT };
                        let stroke = if sel { Stroke::new(1.0_f32, ACCENT) } else { Stroke::NONE };
                        let painter = ui.painter();
                        painter.rect(rect, 10, fill, stroke, egui::StrokeKind::Inside);
                        let ok = Path::new(&p.save_path).exists();
                        painter.circle_filled(rect.left_center() + vec2(20.0, 0.0), 5.0, if ok { GREEN } else { RED });
                        painter.text(
                            rect.left_center() + vec2(36.0, 0.0),
                            Align2::LEFT_CENTER,
                            &p.game_name,
                            egui::FontId::proportional(14.0),
                            TEXT,
                        );
                        if resp.double_clicked() {
                            acts.push(Act::Select(i));
                            acts.push(Act::Edit);
                        } else if resp.clicked() {
                            acts.push(Act::Select(i));
                        }
                    }
                });
            });
            ui.horizontal(|ui| {
                let bw = ((ui.available_width() - 2.0 * ui.spacing().item_spacing.x) / 3.0).floor();
                let free = !self.busy;
                let sel = self.selected.is_some();
                if wide_button(ui, t("+ 추가", "+ Add"), Kind::Normal, free, bw) {
                    acts.push(Act::Add);
                }
                if wide_button(ui, t("수정", "Edit"), Kind::Normal, free && sel, bw) {
                    acts.push(Act::Edit);
                }
                if wide_button(ui, t("삭제", "Delete"), Kind::Danger, free && sel, bw) {
                    acts.push(Act::Delete);
                }
            });
        });
    }

    fn draw_info(&mut self, ui: &mut egui::Ui, height: f32, acts: &mut Vec<Act>) {
        let stats = self.current_stats();
        let project = self.selected.and_then(|i| self.projects.get(i)).cloned();
        card_fixed(ui, t("게임 정보", "Game info"), height, |ui| {
            let gap = ui.spacing().item_spacing.y;
            let grid_h = (ui.available_height() - H - gap).max(40.0);
            ui.push_id("info", |ui| {
                // 창이 작으면 이 칸 안에서만 스크롤된다
                egui::ScrollArea::vertical().max_height(grid_h).auto_shrink([false, false]).show(ui, |ui| {
                    ui.spacing_mut().interact_size.y = 22.0; // 표 줄 높이를 글자 높이에 맞춤
                    egui::Grid::new("info_grid").num_columns(2).spacing([14.0, 4.0]).show(ui, |ui| {
                        let row = |ui: &mut egui::Ui, k: &str, v: RichText| {
                            ui.label(RichText::new(k).color(MUTED));
                            ui.add(egui::Label::new(v.strong()).wrap());
                            ui.end_row();
                        };
                        let keys = [
                            t("이름", "Name"),
                            t("경로", "Path"),
                            t("타입", "Type"),
                            t("백업", "Backups"),
                            t("상태", "Status"),
                            t("파일", "Files"),
                            t("마지막 수정", "Last modified"),
                        ];
                        match (&project, stats) {
                            (Some(p), Some(s)) => {
                                row(ui, keys[0], RichText::new(&p.game_name));
                                row(ui, keys[1], RichText::new(&p.save_path));
                                row(ui, keys[2], RichText::new(if p.is_file() { t("파일 하나", "Single file") } else { t("폴더", "Folder") }));
                                row(ui, keys[3], RichText::new(tf!("{}개", "{}", p.max_backups)));
                                row(
                                    ui,
                                    keys[4],
                                    if s.exists { RichText::new(t("정상", "OK")).color(GREEN) } else { RichText::new(t("경로 없음", "Path not found")).color(RED) },
                                );
                                row(ui, keys[5], RichText::new(tf!("{}개 · {}", "{} · {}", s.count, fmt_size(s.size))));
                                row(ui, keys[6], RichText::new(if s.mtime > 0 { fmt_time(s.mtime) } else { "-".into() }));
                            }
                            _ => {
                                for k in keys {
                                    row(ui, k, RichText::new("-"));
                                }
                            }
                        }
                    });
                });
            });
            ui.with_layout(Layout::top_down(Align::Center), |ui| {
                if wide_button(ui, t("폴더 열기", "Open folder"), Kind::Normal, project.is_some(), ui.available_width()) {
                    acts.push(Act::OpenFolder);
                }
            });
        });
    }

    fn draw_sync(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
        card(ui, t("동기화", "Sync"), |ui| {
            let busy = self.busy;
            let sel = self.selected.is_some();
            let games = !self.projects.is_empty();
            ui.horizontal(|ui| {
                ui.add_sized([100.0, H], egui::Label::new(t("P2P 상대", "P2P device")));
                let text = self
                    .peer_sel
                    .as_ref()
                    .and_then(|(ip, port)| self.peers.iter().find(|p| &p.ip == ip && p.port == *port))
                    .map(|p| format!("{}  ({})", p.name, p.ip))
                    .unwrap_or_else(|| t("찾는 중...", "Searching...").into());
                ui.add_enabled_ui(!busy, |ui| {
                    ui.spacing_mut().interact_size.y = H;
                    egui::ComboBox::new("peer_combo", "").selected_text(text).width(260.0).show_ui(ui, |ui| {
                        for p in &self.peers {
                            ui.selectable_value(&mut self.peer_sel, Some((p.ip.clone(), p.port)), format!("{}  ({})", p.name, p.ip));
                        }
                    });
                });
                let has_peer = self.peer_sel.is_some();
                if button(ui, t("선택 게임 동기화", "Sync selected"), Kind::Primary, !busy && has_peer && sel) {
                    acts.push(Act::Sync { cloud: false, all: false });
                }
                if button(ui, t("전체 동기화", "Sync all"), Kind::Normal, !busy && has_peer && games) {
                    acts.push(Act::Sync { cloud: false, all: true });
                }
            });
            ui.horizontal(|ui| {
                ui.add_sized([100.0, H], egui::Label::new(t("구글 드라이브", "Google Drive")));
                let ok = self.logged_in;
                if button(ui, t("선택 게임 동기화", "Sync selected"), Kind::Primary, !busy && ok && sel) {
                    acts.push(Act::Sync { cloud: true, all: false });
                }
                if button(ui, t("전체 동기화", "Sync all"), Kind::Normal, !busy && ok && games) {
                    acts.push(Act::Sync { cloud: true, all: true });
                }
                if button(ui, t("클라우드에서 삭제", "Delete from cloud"), Kind::Danger, !busy && ok && sel) {
                    acts.push(Act::CloudDelete);
                }
            });
            // 진행 막대: 0일 때는 빈 막대만 (egui 기본 막대는 0에서도 둥근 점이 보인다)
            let h = ui.spacing().interact_size.y;
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
            let r = (h / 2.0) as u8;
            ui.painter().rect_filled(rect, r, LOG_BG);
            let p = self.progress.clamp(0.0, 1.0);
            if p > 0.0 {
                let mut fill = rect;
                fill.set_width((rect.width() * p).max(h));
                ui.painter().rect_filled(fill, r, ACCENT);
            }
        });
    }

    fn draw_log(&mut self, ui: &mut egui::Ui, height: f32) {
        card_fixed(ui, t("로그", "Log"), height, |ui| {
            egui::Frame::new()
                .fill(LOG_BG)
                .stroke(Stroke::new(1.0_f32, BORDER))
                .corner_radius(10)
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let h = (ui.available_height() - 4.0).max(30.0);
                    ui.push_id("log", |ui| {
                        egui::ScrollArea::vertical()
                            .stick_to_bottom(true)
                            .auto_shrink([false, false])
                            .max_height(h)
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 2.0;
                                for (t, line) in &self.logs {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(RichText::new(t).monospace().color(LOG_TIME));
                                        ui.label(RichText::new(line).monospace().color(LOG_TEXT));
                                    });
                                }
                            });
                    });
                });
        });
    }

    fn draw_main(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
        self.draw_header(ui, acts);
        let gap = ui.spacing().item_spacing.y;
        // 동기화 칸은 내용 높이(약 150)로 고정, 나머지를 게임 영역과 로그가 약 6:4 로 나눈다
        let rest = (ui.available_height() - SYNC_CARD_H - gap * 2.0).max(240.0);
        let body_h = (rest * 0.66).clamp(200.0, 560.0).floor();
        ui.horizontal_top(|ui| {
            let col_gap = 12.0;
            ui.spacing_mut().item_spacing.x = col_gap;
            let w = ui.available_width();
            let lw = ((w - col_gap) * 0.55).floor();
            let rw = w - col_gap - lw;
            ui.allocate_ui_with_layout(vec2(lw, body_h), Layout::top_down(Align::Min), |ui| {
                self.draw_games(ui, body_h, acts)
            });
            ui.allocate_ui_with_layout(vec2(rw, body_h), Layout::top_down(Align::Min), |ui| {
                self.draw_info(ui, body_h, acts)
            });
        });
        self.draw_sync(ui, acts);
        let log_h = ui.available_height().max(80.0).floor();
        self.draw_log(ui, log_h);
    }

    // ---------------- 동작 ----------------
    fn apply(&mut self, a: Act) {
        match a {
            Act::Select(i) => {
                self.selected = Some(i);
                self.stats = None;
            }
            Act::Add => {
                self.game_form = Some(GameForm {
                    editing: None,
                    name: String::new(),
                    path: String::new(),
                    last_path: String::new(),
                    ttype: "folder".into(),
                    backups: 5,
                    error: String::new(),
                })
            }
            Act::Edit => {
                if let Some(i) = self.selected {
                    let p = &self.projects[i];
                    self.game_form = Some(GameForm {
                        editing: Some(i),
                        name: p.game_name.clone(),
                        path: p.save_path.clone(),
                        last_path: p.save_path.clone(),
                        ttype: p.target_type.clone(),
                        backups: p.max_backups.max(1),
                        error: String::new(),
                    });
                }
            }
            Act::Delete => {
                if let Some(i) = self.selected {
                    self.confirm = Some(Confirm::DeleteGame(i));
                }
            }
            Act::OpenFolder => {
                if let Some(p) = self.selected.and_then(|i| self.projects.get(i)) {
                    let mut path = PathBuf::from(&p.save_path);
                    if p.is_file() || path.is_file() {
                        path = path.parent().map(|x| x.to_path_buf()).unwrap_or(path);
                    }
                    if !path.exists() {
                        self.log(tf!("경로 없음: {}", "Path not found: {}", path.display()));
                    } else if let Err(e) = open_path(&path) {
                        self.log(tf!("폴더 열기 실패: {}", "Failed to open folder: {}", e));
                    }
                }
            }
            Act::Sync { cloud, all } => self.start_sync(cloud, all),
            Act::CloudDelete => {
                if let Some(p) = self.selected.and_then(|i| self.projects.get(i)) {
                    self.confirm = Some(Confirm::CloudDelete(p.game_name.clone()));
                }
            }
            Act::Language(english) => {
                set_english(english);
                let mut s = load_settings();
                s.language = if english { "en" } else { "ko" }.into();
                if let Err(e) = save_settings(&s) {
                    self.log(tf!("설정 저장 실패: {}", "Failed to save settings: {}", e));
                }
            }
            Act::OpenDrive => {
                let s = load_settings();
                self.drive_form = Some(DriveForm {
                    client_id: s.gdrive_client_id,
                    secret: s.gdrive_client_secret,
                    status: String::new(),
                    busy: false,
                });
            }
            Act::About => self.about = true,
            Act::CheckUpdate => self.check_update(),
        }
    }

    fn check_update(&mut self) {
        self.update = Some(Upd::Checking);
        let send = self.sender();
        thread::spawn(move || send(Ev::UpdateChecked(upd::check_latest().map_err(|e| e.to_string()))));
    }

    fn start_update_download(&mut self, rel: Release) {
        let send = self.sender();
        let r = rel.clone();
        self.update = Some(Upd::Downloading(rel, 0.0));
        thread::spawn(move || {
            let result = (|| -> anyhow::Result<PathBuf> {
                let target = upd::target_file()?;
                let p = send.clone();
                upd::download(&r, &target, &move |got, total| p(Ev::UpdateProgress(got, total)))?;
                upd::install(&target)?;
                Ok(target)
            })();
            send(Ev::UpdateInstalled(result.map_err(|e| format!("{e:#}"))));
        });
    }

    fn draw_update(&mut self, ctx: &egui::Context) {
        let Some(state) = &self.update else { return };
        let (mut close, mut download, mut restart, mut retry) = (false, false, false, false);
        egui::Window::new(t("업데이트", "Update"))
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_width(460.0);
                ui.label(RichText::new(tf!("지금 버전: {}", "Current version: {}", APP_VERSION)).color(MUTED));
                ui.add_space(4.0);
                let busy = matches!(state, Upd::Checking | Upd::Downloading(..));
                match state {
                    Upd::Checking => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(t("새 버전을 확인하는 중...", "Checking for a new version..."));
                        });
                    }
                    Upd::Latest => {
                        ui.label(RichText::new(t("최신 버전을 쓰고 있습니다.", "You are using the latest version.")).color(GREEN));
                    }
                    Upd::Error(e) => {
                        ui.label(RichText::new(tf!("확인하지 못했습니다: {}", "Could not check: {}", e)).color(RED));
                        ui.hyperlink_to(t("릴리스 페이지 열기 →", "Open the releases page →"), upd::RELEASES_URL);
                    }
                    Upd::Available(rel) | Upd::Downloading(rel, _) => {
                        ui.label(RichText::new(tf!("새 버전 {}이(가) 있습니다.", "Version {} is available.", rel.version)).color(ACCENT).strong());
                        ui.label(RichText::new(tf!("받을 파일: {} ({})", "File: {} ({})", rel.asset_name, fmt_size(rel.asset_size))).color(MUTED).size(12.5));
                        if !rel.notes.is_empty() {
                            ui.add_space(4.0);
                            ui.label(RichText::new(t("바뀐 내용", "What's new")).strong());
                            egui::Frame::new().fill(LOG_BG).corner_radius(8).inner_margin(egui::Margin::same(8)).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                egui::ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
                                    ui.label(RichText::new(&rel.notes).size(12.5));
                                });
                            });
                        }
                        ui.hyperlink_to(t("릴리스 페이지 →", "Release page →"), &rel.page);
                        if let Upd::Downloading(_, p) = state {
                            ui.add_space(4.0);
                            ui.label(tf!("받는 중... {:.0}%", "Downloading... {:.0}%", p * 100.0));
                            let h = 10.0;
                            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
                            ui.painter().rect_filled(rect, 5, LOG_BG);
                            if *p > 0.0 {
                                let mut f = rect;
                                f.set_width((rect.width() * p).max(h));
                                ui.painter().rect_filled(f, 5, ACCENT);
                            }
                        } else {
                            ui.label(RichText::new(t("받아서 지금 파일을 바꿀까요? 게임 목록과 설정, 로그인 정보는 그대로 둡니다.", "Download it and replace this program? Your game list, settings and sign-in are kept.")).size(12.5));
                        }
                    }
                    Upd::Installed(rel, _) => {
                        ui.label(RichText::new(tf!("{} 버전으로 바꿨습니다.", "Updated to version {}.", rel.version)).color(GREEN).strong());
                        ui.label(t("다시 시작하면 새 버전이 실행됩니다. 지금 다시 시작할까요?", "Restart to run the new version. Restart now?"));
                    }
                }
                ui.add_space(6.0);
                ui.allocate_ui_with_layout(vec2(ui.available_width(), H), Layout::right_to_left(Align::Center), |ui| {
                    match state {
                        Upd::Available(_) => {
                            if button(ui, t("받기", "Download"), Kind::Primary, true) {
                                download = true;
                            }
                            if button(ui, t("나중에", "Later"), Kind::Normal, true) {
                                close = true;
                            }
                        }
                        Upd::Installed(..) => {
                            if button(ui, t("다시 시작", "Restart"), Kind::Primary, true) {
                                restart = true;
                            }
                            if button(ui, t("나중에", "Later"), Kind::Normal, true) {
                                close = true;
                            }
                        }
                        Upd::Error(_) => {
                            if button(ui, t("닫기", "Close"), Kind::Normal, true) {
                                close = true;
                            }
                            if button(ui, t("다시 확인", "Try again"), Kind::Normal, true) {
                                retry = true;
                            }
                        }
                        _ => {
                            if button(ui, t("닫기", "Close"), Kind::Normal, !busy) {
                                close = true;
                            }
                        }
                    }
                });
            });
        if download {
            if let Some(Upd::Available(rel)) = self.update.take() {
                self.start_update_download(rel);
            }
        } else if restart {
            if let Some(Upd::Installed(_, path)) = &self.update {
                match upd::restart(path) {
                    Ok(()) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                    Err(e) => self.update = Some(Upd::Error(format!("{e:#}"))),
                }
            }
        } else if retry {
            self.check_update();
        } else if close {
            self.update = None;
        }
    }

    fn draw_about(&mut self, ctx: &egui::Context) {
        if !self.about {
            return;
        }
        let (mut close, mut check) = (false, false);
        egui::Window::new(t("정보", "About"))
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_width(520.0);
                ui.label(RichText::new(format!("{APP_NAME} {APP_VERSION}")).size(22.0).strong());
                ui.label(RichText::new(t("스팀 클라우드가 없는 게임의 세이브를 기기끼리, 또는 구글 드라이브로 동기화합니다.", "Syncs saves for games without Steam Cloud, between devices or through Google Drive.")).color(MUTED));
                ui.add_space(6.0);
                egui::Grid::new("about").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
                    ui.label(RichText::new(t("제작자", "Author")).color(MUTED));
                    ui.label(APP_AUTHOR);
                    ui.end_row();
                    ui.label(RichText::new("GitHub").color(MUTED));
                    ui.hyperlink_to(upd::REPO_URL.trim_start_matches("https://"), upd::REPO_URL);
                    ui.end_row();
                    ui.label(RichText::new(t("라이선스", "License")).color(MUTED));
                    ui.hyperlink_to("GNU GPL v3.0", format!("{}/blob/main/LICENSE", upd::REPO_URL));
                    ui.end_row();
                    ui.label(RichText::new(t("새 버전", "Releases")).color(MUTED));
                    ui.hyperlink_to(t("릴리스 페이지", "Releases page"), upd::RELEASES_URL);
                    ui.end_row();
                });
                ui.add_space(6.0);
                ui.label(
                    RichText::new(t(
                        "이 프로그램은 자유 소프트웨어입니다. GNU GPL 3.0 조건에 따라 누구나 다시 배포하거나 고칠 수 있습니다. 이 프로그램은 쓸모 있기를 바라며 배포하지만, 어떠한 보증도 하지 않습니다.",
                        "This program is free software. You can redistribute and modify it under the terms of the GNU GPL 3.0. It is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY.",
                    ))
                    .size(12.5),
                );
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.label(
                        RichText::new(t(
                            "사용한 오픈소스: egui, eframe, winit, reqwest, serde, sha2, chrono 등 (MIT, Apache-2.0 등).",
                            "Open source used: egui, eframe, winit, reqwest, serde, sha2, chrono and others (MIT, Apache-2.0 and others).",
                        ))
                        .color(MUTED)
                        .size(12.5),
                    );
                    ui.hyperlink_to(
                        RichText::new(t("전체 목록", "Full list")).size(12.5),
                        format!("{}/blob/main/THIRD_PARTY_LICENSES.md", upd::REPO_URL),
                    );
                });
                ui.add_space(8.0);
                ui.allocate_ui_with_layout(vec2(ui.available_width(), H), Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, t("닫기", "Close"), Kind::Normal, true) {
                        close = true;
                    }
                    if button(ui, t("업데이트 확인", "Check for updates"), Kind::Primary, true) {
                        check = true;
                    }
                });
            });
        if close {
            self.about = false;
        }
        if check {
            self.about = false;
            self.check_update();
        }
    }

    fn start_sync(&mut self, cloud: bool, all: bool) {
        if self.busy {
            return;
        }
        let names: Vec<String> = if all {
            self.projects.iter().map(|p| p.game_name.clone()).collect()
        } else {
            match self.selected.and_then(|i| self.projects.get(i)) {
                Some(p) => vec![p.game_name.clone()],
                None => return,
            }
        };
        if names.is_empty() {
            return;
        }
        let projects = self.projects.clone();
        let send = self.sender();
        self.busy = true;
        self.progress = 0.0;
        self.log(tf!("{} 동기화 시작 ({}개)", "{} sync started ({} games)", if cloud { t("구글 드라이브", "Google Drive") } else { "P2P" }, names.len()));

        if cloud {
            let drive = self.drive.clone();
            thread::spawn(move || {
                let log = |s: String| send(Ev::Log(s));
                let mut prog = |i, t, d, s| send(Ev::Progress(i, t, d, s));
                let mut d = drive.lock().unwrap();
                if let Err(e) = sync_with_cloud(&mut *d, &projects, &names, &log, &mut prog) {
                    log(tf!("오류: {}", "Error: {}", e));
                }
                send(Ev::SyncDone);
            });
        } else {
            let Some((ip, port)) = self.peer_sel.clone() else {
                self.busy = false;
                self.log(t("연결할 상대가 없습니다.", "No device to connect to."));
                return;
            };
            thread::spawn(move || {
                let log = |s: String| send(Ev::Log(s));
                let mut prog = |i, t, d, s| send(Ev::Progress(i, t, d, s));
                let r = PeerClient::new(&ip, port).and_then(|c| sync_with_peer(&c, &projects, &names, &log, &mut prog));
                if let Err(e) = r {
                    log(tf!("오류: {}", "Error: {}", e));
                }
                send(Ev::SyncDone);
            });
        }
    }

    fn save_game_form(&mut self) {
        let Some(form) = self.game_form.as_mut() else { return };
        let name = form.name.trim().to_string();
        let path = form.path.trim().trim_matches('"').to_string();
        if name.is_empty() {
            form.error = t("게임 이름을 입력하십시오.", "Enter a game name.").into();
            return;
        }
        if path.is_empty() {
            form.error = t("세이브 경로를 입력하십시오.", "Enter a save path.").into();
            return;
        }
        let key = normalize(&name);
        let dup = self
            .projects
            .iter()
            .enumerate()
            .any(|(i, p)| Some(i) != form.editing && normalize(&p.game_name) == key);
        if dup {
            form.error = t("이미 등록된 게임입니다.", "This game is already registered.").into();
            return;
        }
        let project = Project { game_name: name, save_path: path, target_type: form.ttype.clone(), max_backups: form.backups };
        let idx = match form.editing {
            Some(i) => {
                self.projects[i] = project;
                i
            }
            None => {
                self.projects.push(project);
                self.projects.len() - 1
            }
        };
        self.game_form = None;
        self.selected = Some(idx);
        self.persist();
    }

    // ---------------- 창 ----------------
    fn draw_game_form(&mut self, ctx: &egui::Context) {
        let browser_open = self.browser.is_some();
        let Some(form) = self.game_form.as_mut() else { return };
        let (mut save, mut close, mut browse) = (false, false, false);
        let title = if form.editing.is_some() { t("게임 수정", "Edit game") } else { t("게임 추가", "Add game") };
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_width(560.0);
                ui.add_enabled_ui(!browser_open, |ui| {
                    ui.label(t("게임 이름", "Game name"));
                    ui.add(
                        egui::TextEdit::singleline(&mut form.name)
                            .hint_text("모든 기기에서 같은 이름으로 등록해야 서로 연결됩니다")
                            .desired_width(f32::INFINITY)
                            .min_size(vec2(0.0, H)),
                    );
                    ui.label(t("세이브 경로", "Save path"));
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut form.path)
                                .hint_text("경로를 붙여넣거나 [찾아보기]를 누르십시오")
                                .desired_width(ui.available_width() - 100.0)
                                .min_size(vec2(0.0, H)),
                        );
                        if button(ui, t("찾아보기", "Browse"), Kind::Normal, true) {
                            browse = true;
                        }
                    });
                    ui.label(RichText::new(t("찾아보기 창에는 숨김 폴더도 표시됩니다.", "The Browse window also shows hidden folders.")).size(12.0).color(MUTED));
                    ui.label(t("대상 타입", "Target type"));
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut form.ttype, "folder".to_string(), t("폴더", "Folder"));
                        ui.radio_value(&mut form.ttype, "file".to_string(), t("파일 하나", "Single file"));
                    });
                    ui.label(t("백업 개수 (덮어쓰기 전에 보관할 이전 파일 수)", "Backups (old copies kept before overwriting)"));
                    ui.add(egui::Slider::new(&mut form.backups, 1..=100));
                    if !form.error.is_empty() {
                        ui.label(RichText::new(&form.error).color(RED));
                    }
                    ui.add_space(4.0);
                    ui.allocate_ui_with_layout(vec2(ui.available_width(), H), Layout::right_to_left(Align::Center), |ui| {
                        if button(ui, t("저장", "Save"), Kind::Primary, true) {
                            save = true;
                        }
                        if button(ui, t("취소", "Cancel"), Kind::Normal, true) {
                            close = true;
                        }
                    });
                });
            });
        // 붙여넣은 경로가 파일인지 폴더인지 자동 판별
        if form.path != form.last_path {
            form.last_path = form.path.clone();
            let p = PathBuf::from(form.path.trim().trim_matches('"'));
            if p.is_file() {
                form.ttype = "file".into();
            } else if p.is_dir() {
                form.ttype = "folder".into();
            }
        }
        if browse {
            let want_file = form.ttype == "file";
            let start = form.path.clone();
            self.browser = Some(FileBrowser::new(want_file, &start));
        }
        if close {
            self.game_form = None;
        } else if save {
            self.save_game_form();
        }
    }

    fn draw_browser(&mut self, ctx: &egui::Context) {
        let Some(b) = self.browser.as_mut() else { return };
        match b.show(ctx) {
            BrowserResult::Pending => {}
            BrowserResult::Cancel => self.browser = None,
            BrowserResult::Chosen(p) => {
                self.browser = None;
                if let Some(f) = self.game_form.as_mut() {
                    f.path = p;
                }
            }
        }
    }

    fn draw_drive_form(&mut self, ctx: &egui::Context) {
        let logged_in = self.logged_in;
        let send = self.sender();
        let Some(form) = self.drive_form.as_mut() else { return };
        let (mut login, mut logout, mut close) = (false, false, false);
        egui::Window::new(t("구글 드라이브 연결", "Connect Google Drive"))
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_width(600.0);
                ui.label(RichText::new(t("클라이언트 ID 발급 방법 (최초 1회, 무료, 카드 등록 불필요)", "How to get a Client ID (once, free, no card needed)")).strong());
                let step = |ui: &mut egui::Ui, n: &str, text: &str, link: Option<(&str, &str)>| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.label(RichText::new(n).color(ACCENT).strong());
                        ui.label(RichText::new(text).color(MUTED));
                        if let Some((label, url)) = link {
                            ui.hyperlink_to(label, url);
                        }
                    });
                };
                step(ui, "1.", t("새 프로젝트를 만듭니다.", "Create a new project."), Some(("프로젝트 만들기", "https://console.cloud.google.com/projectcreate")));
                step(ui, "2.", t("Google Drive API를 [사용]으로 설정합니다.", "Enable the Google Drive API."), Some(("Drive API", "https://console.cloud.google.com/apis/library/drive.googleapis.com")));
                step(ui, "3.", t("Google 인증 플랫폼에서 [시작하기] → 앱 이름·이메일 입력, 대상은 '외부'.", "Google Auth Platform → [Get started] → app name and email, audience 'External'."), Some(("인증 플랫폼", "https://console.cloud.google.com/auth/overview")));
                step(ui, "4.", t("데이터 액세스 → [범위 추가 또는 삭제] → '.../auth/drive.file' 추가 후 저장.", "Data Access → [Add or remove scopes] → add '.../auth/drive.file' and save."), None);
                step(ui, "5.", t("대상 → 테스트 사용자에 로그인할 본인 구글 이메일을 추가합니다.", "Audience → add your Google email as a test user."), None);
                step(ui, "6.", t("클라이언트 → [클라이언트 만들기] → 유형 '데스크톱 앱' → ID와 보안 비밀번호를 아래에 붙여넣습니다.", "Clients → [Create client] → type 'Desktop app' → paste the ID and secret below."), None);
                ui.label(
                    RichText::new(t("앱을 게시하지 않은 상태(테스트 중)에서는 7일마다 다시 로그인해야 합니다. 게시 방법과 제한은 가이드를 참고하십시오.", "While the app is not published (Testing), you must sign in again every 7 days. See the guide for publishing and limits."))
                        .color(YELLOW)
                        .size(12.5),
                );
                ui.hyperlink_to(
                    t("자세한 설정 가이드 →", "Detailed setup guide →"),
                    if is_en() { GUIDE_EN } else { GUIDE_KO },
                );
                ui.label(RichText::new(t("드라이브에는 SaveDeck 폴더가 만들어지며, 이 앱이 만든 파일에만 접근합니다.", "A SaveDeck folder is created in your Drive. The app can only access files it created.")).color(MUTED).size(12.5));
                ui.add_space(4.0);
                ui.add_enabled_ui(!form.busy, |ui| {
                    ui.label(t("클라이언트 ID", "Client ID"));
                    ui.add(egui::TextEdit::singleline(&mut form.client_id).desired_width(f32::INFINITY).min_size(vec2(0.0, H)));
                    ui.label(t("클라이언트 보안 비밀번호", "Client secret"));
                    ui.add(egui::TextEdit::singleline(&mut form.secret).password(true).desired_width(f32::INFINITY).min_size(vec2(0.0, H)));
                });
                let status = if !form.status.is_empty() {
                    form.status.clone()
                } else if form.busy {
                    t("브라우저에서 구글 승인을 진행하십시오...", "Continue the Google sign-in in your browser...").into()
                } else if logged_in {
                    t("상태: 로그인됨", "Status: signed in").into()
                } else {
                    t("상태: 로그인 안 됨", "Status: not signed in").into()
                };
                ui.label(RichText::new(status).color(if logged_in { GREEN } else { MUTED }));
                ui.horizontal(|ui| {
                    if button(ui, t("구글 로그인", "Sign in with Google"), Kind::Primary, !form.busy) {
                        login = true;
                    }
                    if button(ui, t("로그아웃", "Sign out"), Kind::Normal, !form.busy && logged_in) {
                        logout = true;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if button(ui, t("닫기", "Close"), Kind::Normal, !form.busy) {
                            close = true;
                        }
                    });
                });
            });

        if login || close {
            let mut s = load_settings();
            s.gdrive_client_id = form.client_id.trim().to_string();
            s.gdrive_client_secret = form.secret.trim().to_string();
            if let Err(e) = save_settings(&s) {
                form.status = tf!("설정 저장 실패: {}", "Failed to save settings: {}", e);
                return;
            }
        }
        if login {
            if form.client_id.trim().is_empty() || form.secret.trim().is_empty() {
                form.status = t("클라이언트 ID와 보안 비밀번호를 입력하십시오.", "Enter the Client ID and client secret.").into();
            } else {
                form.busy = true;
                form.status.clear();
                let drive = self.drive.clone();
                thread::spawn(move || {
                    let r = drive
                        .lock()
                        .unwrap()
                        .login(&|url| {
                            let _ = webbrowser::open(url);
                        })
                        .map_err(|e| e.to_string());
                    send(Ev::LoginDone(r));
                });
            }
        }
        if logout {
            self.drive.lock().unwrap().logout();
            form.status = t("로그아웃되었습니다.", "Signed out.").into();
            self.refresh_cloud();
            self.log(t("구글 드라이브 로그아웃", "Signed out of Google Drive"));
        }
        if close {
            self.drive_form = None;
            self.refresh_cloud();
        }
    }

    fn draw_confirm(&mut self, ctx: &egui::Context) {
        let Some(c) = &self.confirm else { return };
        let (title, text) = match c {
            Confirm::DeleteGame(i) => (
                t("게임 삭제", "Delete game"),
                tf!(
                    "'{}'을(를) 목록에서 삭제합니까?\n세이브 파일은 지워지지 않습니다.",
                    "Remove '{}' from the list?\nThe save files are not deleted.",
                    self.projects.get(*i).map(|p| p.game_name.as_str()).unwrap_or("")
                ),
            ),
            Confirm::CloudDelete(name) => (
                t("클라우드에서 삭제", "Delete from cloud"),
                tf!(
                    "구글 드라이브의 '{}' 세이브를 삭제합니까?\n이 기기의 파일은 지워지지 않습니다. 드라이브 휴지통을 거치지 않고 영구 삭제됩니다.",
                    "Delete the '{}' save from Google Drive?\nFiles on this device are not deleted. It is deleted permanently, without going to the Drive trash.",
                    name
                ),
            ),
        };
        let (mut yes, mut no) = (false, false);
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_width(440.0);
                ui.label(text);
                ui.add_space(6.0);
                ui.allocate_ui_with_layout(vec2(ui.available_width(), H), Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, t("삭제", "Delete"), Kind::Danger, true) {
                        yes = true;
                    }
                    if button(ui, t("취소", "Cancel"), Kind::Normal, true) {
                        no = true;
                    }
                });
            });
        if no {
            self.confirm = None;
        }
        if yes {
            match self.confirm.take() {
                Some(Confirm::DeleteGame(i)) if i < self.projects.len() => {
                    self.projects.remove(i);
                    self.selected = if self.projects.is_empty() { None } else { Some(i.min(self.projects.len() - 1)) };
                    self.persist();
                }
                Some(Confirm::CloudDelete(name)) => {
                    self.busy = true;
                    let drive = self.drive.clone();
                    let send = self.sender();
                    thread::spawn(move || {
                        let r = delete_game(&mut *drive.lock().unwrap(), &name).map_err(|e| e.to_string());
                        send(Ev::CloudDeleteDone(r));
                    });
                }
                _ => {}
            }
        }
    }
}

/// 리눅스(스팀덱) 한글 입력 보정.
///
/// 스팀덱(Wayland) 입력기는 조합 중 글자를 "조합 중" 으로 보내지 않고, 글쇠를 누를 때마다
/// "앞 글자 1개 지우기 + 새 글자 넣기" 를 보낸다 (ㄹ → 로 → 롭 → 로보 → 봇).
/// 창 라이브러리(winit)가 이 중 "지우기" 를 버리기 때문에 글자가 쌓인다(ㄹ로롭로보봇).
/// 그래서 새로 들어온 글자가 바로 앞 글자를 이어서 조합한 것이면, 앞 글자를 지우고 넣는다.
/// 조합 중 글자를 제대로 보내는 입력기(Preedit)도 그대로 처리한다.
#[derive(Default)]
#[cfg_attr(windows, allow(dead_code))]
struct ImeFix {
    /// 입력칸에 들어가 있는 조합 중 글자 수 (Preedit 방식 입력기)
    preedit_chars: usize,
    /// 마지막으로 넣은 한글 (아직 조합이 이어질 수 있는 글자)
    composing: Option<char>,
}

/// 한글 글자를 자모로 푼다. 겹받침·겹모음도 낱자로 푼다 (닭 → ㄷㅏㄹㄱ, 과 → ㄱㅗㅏ).
#[cfg(not(windows))]
fn hangul_jamo(s: &str) -> Vec<char> {
    const L: &[char] = &['ㄱ', 'ㄲ', 'ㄴ', 'ㄷ', 'ㄸ', 'ㄹ', 'ㅁ', 'ㅂ', 'ㅃ', 'ㅅ', 'ㅆ', 'ㅇ', 'ㅈ', 'ㅉ', 'ㅊ', 'ㅋ', 'ㅌ', 'ㅍ', 'ㅎ'];
    const V: &[char] = &['ㅏ', 'ㅐ', 'ㅑ', 'ㅒ', 'ㅓ', 'ㅔ', 'ㅕ', 'ㅖ', 'ㅗ', 'ㅘ', 'ㅙ', 'ㅚ', 'ㅛ', 'ㅜ', 'ㅝ', 'ㅞ', 'ㅟ', 'ㅠ', 'ㅡ', 'ㅢ', 'ㅣ'];
    const T: &[char] = &['ㄱ', 'ㄲ', 'ㄳ', 'ㄴ', 'ㄵ', 'ㄶ', 'ㄷ', 'ㄹ', 'ㄺ', 'ㄻ', 'ㄼ', 'ㄽ', 'ㄾ', 'ㄿ', 'ㅀ', 'ㅁ', 'ㅂ', 'ㅄ', 'ㅅ', 'ㅆ', 'ㅇ', 'ㅈ', 'ㅊ', 'ㅋ', 'ㅌ', 'ㅍ', 'ㅎ'];
    fn split(j: char, out: &mut Vec<char>) {
        let pair: &[char] = match j {
            'ㄳ' => &['ㄱ', 'ㅅ'],
            'ㄵ' => &['ㄴ', 'ㅈ'],
            'ㄶ' => &['ㄴ', 'ㅎ'],
            'ㄺ' => &['ㄹ', 'ㄱ'],
            'ㄻ' => &['ㄹ', 'ㅁ'],
            'ㄼ' => &['ㄹ', 'ㅂ'],
            'ㄽ' => &['ㄹ', 'ㅅ'],
            'ㄾ' => &['ㄹ', 'ㅌ'],
            'ㄿ' => &['ㄹ', 'ㅍ'],
            'ㅀ' => &['ㄹ', 'ㅎ'],
            'ㅄ' => &['ㅂ', 'ㅅ'],
            'ㅘ' => &['ㅗ', 'ㅏ'],
            'ㅙ' => &['ㅗ', 'ㅐ'],
            'ㅚ' => &['ㅗ', 'ㅣ'],
            'ㅝ' => &['ㅜ', 'ㅓ'],
            'ㅞ' => &['ㅜ', 'ㅔ'],
            'ㅟ' => &['ㅜ', 'ㅣ'],
            'ㅢ' => &['ㅡ', 'ㅣ'],
            _ => {
                out.push(j);
                return;
            }
        };
        out.extend_from_slice(pair);
    }
    let mut out = Vec::new();
    for c in s.chars() {
        let u = c as u32;
        if (0xAC00..=0xD7A3).contains(&u) {
            let i = (u - 0xAC00) as usize;
            split(L[i / 588], &mut out);
            split(V[(i % 588) / 28], &mut out);
            if i % 28 > 0 {
                split(T[i % 28 - 1], &mut out);
            }
        } else {
            split(c, &mut out);
        }
    }
    out
}

#[cfg(not(windows))]
fn is_hangul(c: char) -> bool {
    matches!(c as u32, 0xAC00..=0xD7A3 | 0x3131..=0x3163)
}

/// `next` 가 조합 중이던 `prev` 를 고쳐 쓴 글자인가?
/// 이어서 조합(로 → 롭, 롭 → 로보, 달 → 닭) 또는 조합 중 지우기(보 → ㅂ).
#[cfg(not(windows))]
fn continues_composition(prev: char, next: &str) -> bool {
    let a = hangul_jamo(&prev.to_string());
    let b = hangul_jamo(next);
    if b.is_empty() || !next.chars().all(is_hangul) {
        return false;
    }
    (b.len() > a.len() && b.starts_with(&a))
        || (next.chars().count() == 1 && a.len() == b.len() + 1 && a.starts_with(&b))
}

#[cfg(not(windows))]
fn rewrite_ime_events(events: &mut Vec<egui::Event>, st: &mut ImeFix) {
    use egui::{Event, ImeEvent, Key, Modifiers};
    if !events.iter().any(|e| matches!(e, Event::Ime(_))) {
        // 다른 키·클릭·글자가 들어오면 조합은 끝난 것으로 본다
        if events.iter().any(|e| {
            matches!(
                e,
                Event::Key { pressed: true, .. }
                    | Event::PointerButton { pressed: true, .. }
                    | Event::Text(_)
                    | Event::Paste(_)
                    | Event::WindowFocused(_)
            )
        }) {
            *st = ImeFix::default();
        }
        return;
    }
    let backspace = || Event::Key {
        key: Key::Backspace,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    let mut out = Vec::with_capacity(events.len() + 4);
    for ev in events.drain(..) {
        match ev {
            Event::Ime(ImeEvent::Preedit { text, .. }) => {
                out.extend((0..st.preedit_chars).map(|_| backspace()));
                st.preedit_chars = text.chars().count();
                if !text.is_empty() {
                    st.composing = None;
                    out.push(Event::Text(text));
                }
            }
            Event::Ime(ImeEvent::Commit(text)) => {
                if text.is_empty() || text == "\n" || text == "\r" {
                    continue;
                }
                if st.preedit_chars > 0 {
                    out.extend((0..st.preedit_chars).map(|_| backspace()));
                    st.preedit_chars = 0;
                    st.composing = None;
                } else {
                    if st.composing.is_some_and(|c| continues_composition(c, &text)) {
                        out.push(backspace());
                    }
                    st.composing = text.chars().last().filter(|c| is_hangul(*c));
                }
                out.push(Event::Text(text));
            }
            Event::Ime(_) => {}
            other => {
                if matches!(
                    other,
                    Event::Key { pressed: true, .. }
                        | Event::PointerButton { pressed: true, .. }
                        | Event::Text(_)
                        | Event::Paste(_)
                        | Event::WindowFocused(_)
                ) {
                    *st = ImeFix::default();
                }
                out.push(other);
            }
        }
    }
    *events = out;
}

/// 확인용 빌드(--features inputlog): 글자·키·입력기 신호를 설정 폴더의 input_log.txt 에 남긴다
#[cfg(feature = "inputlog")]
fn input_log(events: &[egui::Event], tag: &str) {
    use std::io::Write;
    let lines: Vec<String> = events
        .iter()
        .filter(|e| matches!(e, egui::Event::Text(_) | egui::Event::Ime(_) | egui::Event::Key { .. }))
        .map(|e| format!("{} {tag} {e:?}", chrono::Local::now().format("%H:%M:%S%.3f")))
        .collect();
    if lines.is_empty() {
        return;
    }
    let path = savedeck::config::app_dir().join("input_log.txt");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        for l in lines {
            let _ = writeln!(f, "{l}");
        }
    }
}

#[cfg(all(test, not(windows)))]
mod ime_tests {
    use super::rewrite_ime_events;
    use eframe::egui::{Event, ImeEvent, Key};

    /// 입력칸이 받는 결과를 흉내 낸다: Text 는 뒤에 붙이고, Backspace 는 한 글자 지운다
    fn apply(text: &mut String, events: &[Event]) {
        for e in events {
            match e {
                Event::Text(t) => text.push_str(t),
                Event::Key { key: Key::Backspace, pressed: true, .. } => {
                    text.pop();
                }
                _ => {}
            }
        }
    }

    fn pre(s: &str) -> Event {
        Event::Ime(ImeEvent::Preedit { text: s.into(), active_range_chars: None })
    }

    fn commit(s: &str) -> Event {
        Event::Ime(ImeEvent::Commit(s.into()))
    }

    fn type_frames(frames: Vec<Vec<Event>>) -> String {
        let (mut text, mut st) = (String::new(), super::ImeFix::default());
        for mut f in frames {
            rewrite_ime_events(&mut f, &mut st);
            apply(&mut text, &f);
        }
        text
    }

    /// 스팀덱 방식: 글쇠마다 Preedit("") 들과 Commit(바뀐 글자) 만 온다
    fn deck(commits: &[&str]) -> String {
        type_frames(
            commits
                .iter()
                .map(|c| vec![pre(""), pre(""), commit(c), pre("")])
                .collect(),
        )
    }

    #[test]
    fn deck_robot_from_real_log() {
        assert_eq!(deck(&["ㄹ", "로", "롭", "로보", "봇"]), "로봇");
    }

    #[test]
    fn deck_compound_letters() {
        // 닭, 과, 값
        assert_eq!(deck(&["ㄷ", "다", "달", "닭"]), "닭");
        assert_eq!(deck(&["ㄱ", "고", "과"]), "과");
        assert_eq!(deck(&["ㄱ", "가", "갑", "값"]), "값");
        // 닭이 → 달기 (받침이 다음 글자로 넘어감)
        assert_eq!(deck(&["ㄷ", "다", "달", "닭", "달기"]), "달기");
    }

    #[test]
    fn deck_new_syllable_is_appended() {
        // 각 + ㄱ 는 이어지지 않으므로 따로 붙는다
        assert_eq!(deck(&["ㄱ", "가", "각", "ㄱ"]), "각ㄱ");
        // 봇 + ㅂ
        assert_eq!(deck(&["ㅂ", "보", "봇", "ㅂ", "바"]), "봇바");
    }

    #[test]
    fn deck_backspace_inside_composition() {
        // 로보 다음 조합 중 지우기 → 로ㅂ
        assert_eq!(deck(&["ㄹ", "로", "롭", "로보", "ㅂ"]), "로ㅂ");
    }

    #[test]
    fn deck_space_ends_composition() {
        let mut frames: Vec<Vec<Event>> = ["ㄱ", "가"].iter().map(|c| vec![commit(c)]).collect();
        frames.push(vec![Event::Text(" ".into())]);
        frames.push(vec![commit("ㄱ")]);
        frames.push(vec![commit("가")]);
        assert_eq!(type_frames(frames), "가 가");
    }

    #[test]
    fn deck_english_mixed() {
        let mut frames: Vec<Vec<Event>> = vec![vec![commit("Zelda")]];
        frames.push(vec![commit("ㅅ")]);
        frames.push(vec![commit("시")]);
        assert_eq!(type_frames(frames), "Zelda시");
    }

    #[test]
    fn robot_one_event_per_frame() {
        // ㄹ ㅗ ㅂ ㅗ ㅅ → 로봇
        let frames = vec![
            vec![pre("ㄹ")],
            vec![pre("로")],
            vec![pre("롭")],
            vec![commit("로")],
            vec![pre("보")],
            vec![pre("봇")],
            vec![commit("봇")],
        ];
        assert_eq!(type_frames(frames), "로봇");
    }

    #[test]
    fn robot_with_empty_preedits_and_batched_events() {
        let frames = vec![
            vec![pre(""), pre("ㄹ")],
            vec![pre(""), pre("로"), pre("롭")],
            vec![pre(""), commit("로"), pre("보")],
            vec![pre(""), pre("봇")],
            vec![pre(""), commit("봇")],
        ];
        assert_eq!(type_frames(frames), "로봇");
    }

    #[test]
    fn keeps_existing_text_and_english() {
        let mut frames = vec![vec![Event::Text("Zelda ".into())]];
        frames.push(vec![pre("ㅅ")]);
        frames.push(vec![pre("시")]);
        frames.push(vec![commit("시")]);
        assert_eq!(type_frames(frames), "Zelda 시");
    }
}

impl eframe::App for SaveDeckApp {
    #[cfg(not(windows))]
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        #[cfg(feature = "inputlog")]
        input_log(&raw_input.events, "IN ");
        rewrite_ime_events(&mut raw_input.events, &mut self.ime);
        #[cfg(feature = "inputlog")]
        input_log(&raw_input.events, "OUT");
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = &ui.ctx().clone();
        fit_scale(ctx, ui.max_rect().size());
        self.drain();
        self.peers = self.discovery.peers();
        let still_there = self
            .peer_sel
            .as_ref()
            .map(|(ip, port)| self.peers.iter().any(|p| &p.ip == ip && p.port == *port))
            .unwrap_or(false);
        if !still_there {
            self.peer_sel = self.peers.first().map(|p| (p.ip.clone(), p.port));
        }

        let modal = self.game_form.is_some()
            || self.drive_form.is_some()
            || self.browser.is_some()
            || self.confirm.is_some()
            || self.about
            || self.update.is_some();
        let mut acts = Vec::new();
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin::same(14)))
            .show(ui, |ui| {
                ui.add_enabled_ui(!modal, |ui| self.draw_main(ui, &mut acts));
            });
        for a in acts {
            self.apply(a);
        }
        self.draw_game_form(ctx);
        self.draw_browser(ctx);
        self.draw_drive_form(ctx);
        self.draw_confirm(ctx);
        self.draw_about(ctx);
        self.draw_update(ctx);
        ctx.request_repaint_after(Duration::from_millis(1000));
    }
}
