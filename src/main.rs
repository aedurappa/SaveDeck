#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod ui;

use eframe::egui;
use savedeck::{APP_AUTHOR, APP_NAME, APP_VERSION};

fn load_icon() -> Option<egui::IconData> {
    let bytes = include_bytes!("../assets/icon.png");
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Png).ok()?.into_rgba8();
    let (width, height) = img.dimensions();
    Some(egui::IconData { rgba: img.into_raw(), width, height })
}

fn main() -> eframe::Result<()> {
    // 업데이트 후 다시 시작한 경우: 이전 프로그램이 닫히고 포트를 놓을 때까지 잠깐 기다린다
    if std::env::var_os("SAVEDECK_RESTARTED").is_some() {
        std::thread::sleep(std::time::Duration::from_millis(1500));
    }
    savedeck::update::cleanup();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(format!("{APP_NAME} {APP_VERSION} By {APP_AUTHOR}"))
        // 스팀덱(1280x800) 데스크톱 모드에서 제목 표시줄·작업 표시줄을 빼도 들어가는 크기
        .with_inner_size([1200.0, 680.0])
        .with_min_inner_size([900.0, 560.0])
        .with_app_id("savedeck");
    if let Some(icon) = load_icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native(APP_NAME, options, Box::new(|cc| Ok(Box::new(ui::app::SaveDeckApp::new(cc)))))
}
