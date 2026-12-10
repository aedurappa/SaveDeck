//! 앱 자체 경로 선택 창. 숨김 폴더(.local 등)를 기본으로 보여 주고, 경로를 직접 입력할 수도 있다.
use super::theme::*;
use eframe::egui::{self, vec2, Align, Align2, Layout, RichText};
use savedeck::i18n::t;
use savedeck::tf;
use std::path::{Path, PathBuf};

struct Entry {
    name: String,
    is_dir: bool,
    hidden: bool,
}

pub enum BrowserResult {
    Pending,
    Cancel,
    Chosen(String),
}

pub struct FileBrowser {
    want_file: bool,
    cwd: PathBuf,
    path_text: String,
    entries: Vec<Entry>,
    selected: Option<usize>,
    show_hidden: bool,
    error: String,
    shortcuts: Vec<(String, PathBuf)>,
}

fn is_hidden(path: &Path, name: &str) -> bool {
    if name.starts_with('.') {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if let Ok(m) = std::fs::metadata(path) {
            return m.file_attributes() & 0x2 != 0;
        }
    }
    let _ = path;
    false
}

fn shortcuts() -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
    out.push((t("홈", "Home").into(), home.clone()));
    #[cfg(windows)]
    {
        for (label, rel) in [
            ("AppData\\Roaming", "AppData\\Roaming"),
            ("AppData\\Local", "AppData\\Local"),
            ("AppData\\LocalLow", "AppData\\LocalLow"),
            (t("문서", "Documents"), "Documents"),
            ("Saved Games", "Saved Games"),
        ] {
            out.push((label.into(), home.join(rel)));
        }
        for c in b'C'..=b'Z' {
            let d = format!("{}:\\", c as char);
            if Path::new(&d).exists() {
                out.push((tf!("{} 드라이브", "{}: drive", c as char), PathBuf::from(d)));
            }
        }
    }
    #[cfg(not(windows))]
    {
        for (label, rel) in [
            (".local/share", ".local/share"),
            (".config", ".config"),
            (t("스팀 compatdata", "Steam compatdata"), ".steam/steam/steamapps/compatdata"),
            (t("스팀 compatdata (2)", "Steam compatdata (2)"), ".local/share/Steam/steamapps/compatdata"),
            (t("문서", "Documents"), "Documents"),
        ] {
            out.push((label.into(), home.join(rel)));
        }
        out.push((t("/ (루트)", "/ (root)").into(), PathBuf::from("/")));
    }
    out.into_iter().filter(|(_, p)| p.exists()).collect()
}

impl FileBrowser {
    pub fn new(want_file: bool, start: &str) -> Self {
        let start = PathBuf::from(start.trim().trim_matches('"'));
        let cwd = if start.is_dir() {
            start
        } else if start.is_file() {
            start.parent().map(|p| p.to_path_buf()).unwrap_or_default()
        } else {
            dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"))
        };
        let mut b = Self {
            want_file,
            path_text: String::new(),
            cwd,
            entries: Vec::new(),
            selected: None,
            show_hidden: true,
            error: String::new(),
            shortcuts: shortcuts(),
        };
        b.load();
        b
    }

    fn load(&mut self) {
        self.entries.clear();
        self.selected = None;
        self.error.clear();
        self.path_text = self.cwd.display().to_string();
        match std::fs::read_dir(&self.cwd) {
            Ok(rd) => {
                for e in rd.flatten() {
                    let name = e.file_name().to_string_lossy().into_owned();
                    let path = e.path();
                    let is_dir = path.is_dir();
                    if !is_dir && !self.want_file {
                        continue;
                    }
                    self.entries.push(Entry { hidden: is_hidden(&path, &name), name, is_dir });
                }
                self.entries.sort_by(|a, b| {
                    b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                });
            }
            Err(e) => self.error = tf!("열 수 없습니다: {}", "Cannot open: {}", e),
        }
    }

    fn go(&mut self, p: PathBuf) {
        if p.is_dir() {
            self.cwd = p;
            self.load();
        } else {
            self.error = tf!("폴더가 아닙니다: {}", "Not a folder: {}", p.display());
        }
    }

    fn chosen(&self) -> Option<PathBuf> {
        let sel = self.selected.and_then(|i| self.entries.get(i));
        if self.want_file {
            sel.filter(|e| !e.is_dir).map(|e| self.cwd.join(&e.name))
        } else {
            Some(match sel {
                Some(e) if e.is_dir => self.cwd.join(&e.name),
                _ => self.cwd.clone(),
            })
        }
    }

    pub fn show(&mut self, ctx: &egui::Context) -> BrowserResult {
        let mut result = BrowserResult::Pending;
        let mut nav: Option<PathBuf> = None;
        let title = if self.want_file { t("파일 선택", "Select file") } else { t("폴더 선택", "Select folder") };

        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_width(780.0);
                ui.horizontal(|ui| {
                    if button(ui, t("위로", "Up"), Kind::Normal, self.cwd.parent().is_some()) {
                        nav = self.cwd.parent().map(|p| p.to_path_buf());
                    }
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut self.path_text)
                            .desired_width(ui.available_width() - 80.0)
                            .min_size(vec2(0.0, H)),
                    );
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if button(ui, t("이동", "Go"), Kind::Normal, true) || enter {
                        nav = Some(PathBuf::from(self.path_text.trim().trim_matches('"')));
                    }
                });
                ui.checkbox(&mut self.show_hidden, t("숨김 폴더와 파일 표시", "Show hidden folders and files"));
                if !self.error.is_empty() {
                    ui.label(RichText::new(&self.error).color(RED));
                }

                ui.horizontal_top(|ui| {
                    ui.allocate_ui_with_layout(vec2(200.0, 360.0), Layout::top_down(Align::Min), |ui| {
                        ui.push_id("shortcuts", |ui| {
                            egui::ScrollArea::vertical().max_height(360.0).auto_shrink([false, false]).show(ui, |ui| {
                                for (label, path) in &self.shortcuts {
                                    if wide_button(ui, label, Kind::Normal, true, 186.0) {
                                        nav = Some(path.clone());
                                    }
                                }
                            });
                        });
                    });
                    ui.allocate_ui_with_layout(vec2(ui.available_width(), 360.0), Layout::top_down(Align::Min), |ui| {
                        egui::Frame::new()
                            .fill(LOG_BG)
                            .stroke(egui::Stroke::new(1.0_f32, BORDER))
                            .corner_radius(10)
                            .inner_margin(egui::Margin::same(6))
                            .show(ui, |ui| {
                                ui.push_id("entries", |ui| {
                                    egui::ScrollArea::vertical().max_height(346.0).auto_shrink([false, false]).show(ui, |ui| {
                                        let w = ui.available_width();
                                        for (i, e) in self.entries.iter().enumerate() {
                                            if e.hidden && !self.show_hidden {
                                                continue;
                                            }
                                            let color = if e.hidden { MUTED } else { TEXT };
                                            let (rect, resp) = ui.allocate_exact_size(vec2(w, 26.0), egui::Sense::click());
                                            let sel = self.selected == Some(i);
                                            if sel || resp.hovered() {
                                                ui.painter().rect_filled(rect, 6.0, if sel { SEL_BG } else { HOVER });
                                            }
                                            let font = egui::FontId::proportional(13.5);
                                            if e.is_dir {
                                                ui.painter().text(rect.left_center() + vec2(10.0, 0.0), Align2::LEFT_CENTER, t("[폴더]", "[DIR]"), font.clone(), ACCENT);
                                            }
                                            ui.painter().text(rect.left_center() + vec2(64.0, 0.0), Align2::LEFT_CENTER, &e.name, font, color);
                                            if resp.double_clicked() {
                                                if e.is_dir {
                                                    nav = Some(self.cwd.join(&e.name));
                                                } else if self.want_file {
                                                    result = BrowserResult::Chosen(self.cwd.join(&e.name).display().to_string());
                                                }
                                            } else if resp.clicked() {
                                                self.selected = Some(i);
                                            }
                                        }
                                        if self.entries.is_empty() {
                                            ui.label(RichText::new(t("비어 있습니다.", "Empty.")).color(MUTED));
                                        }
                                    });
                                });
                            });
                    });
                });

                let chosen = self.chosen();
                ui.label(
                    RichText::new(tf!(
                        "선택: {}",
                        "Selected: {}",
                        chosen.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| t("(파일을 고르십시오)", "(choose a file)").into())
                    ))
                    .color(MUTED),
                );
                ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), H), Layout::right_to_left(Align::Center), |ui| {
                    let label = if self.want_file { t("이 파일 선택", "Select this file") } else { t("이 폴더 선택", "Select this folder") };
                    if button(ui, label, Kind::Primary, chosen.is_some()) {
                        if let Some(p) = &chosen {
                            result = BrowserResult::Chosen(p.display().to_string());
                        }
                    }
                    if button(ui, t("취소", "Cancel"), Kind::Normal, true) {
                        result = BrowserResult::Cancel;
                    }
                });
            });

        if let Some(p) = nav {
            self.go(p);
        }
        result
    }
}
