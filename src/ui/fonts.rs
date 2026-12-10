//! 한글 글꼴을 찾아 등록한다. 기본 egui 글꼴에는 한글이 없다.
//! 윈도우는 맑은 고딕, 리눅스(스팀덱)는 fontconfig 가 고른 한글 글꼴이나 Noto CJK 등을 쓴다.
use eframe::egui;
use savedeck::i18n::t;
use savedeck::tf;
use std::path::PathBuf;

fn has_hangul(bytes: &[u8]) -> bool {
    use ab_glyph::Font;
    ab_glyph::FontRef::try_from_slice_and_index(bytes, 0)
        .map(|f| f.glyph_id('한').0 != 0 && f.glyph_id('A').0 != 0)
        .unwrap_or(false)
}

fn candidates() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    #[cfg(windows)]
    {
        let win = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        for f in ["malgun.ttf", "NanumGothic.ttf", "gulim.ttc"] {
            out.push(PathBuf::from(&win).join("Fonts").join(f));
        }
        if let Some(local) = dirs::data_local_dir() {
            out.push(local.join("Microsoft\\Windows\\Fonts\\NanumGothic.ttf"));
        }
    }
    #[cfg(not(windows))]
    {
        // fontconfig 에 한글을 지원하는 글꼴을 물어본다
        for pattern in ["sans-serif:lang=ko", ":lang=ko"] {
            if let Ok(o) = std::process::Command::new("fc-match").args(["-f", "%{file}", pattern]).output() {
                let p = String::from_utf8_lossy(&o.stdout).trim().to_string();
                if !p.is_empty() {
                    out.push(PathBuf::from(p));
                }
            }
        }
        for p in [
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJKkr-Regular.otf",
            "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/nanum/NanumGothic.ttf",
            "/usr/share/fonts/TTF/NanumGothic.ttf",
        ] {
            out.push(PathBuf::from(p));
        }
        // 스팀 클라이언트가 함께 설치하는 글꼴 (스팀덱)
        if let Some(home) = dirs::home_dir() {
            for dir in [".local/share/Steam/clientui/fonts", ".steam/steam/clientui/fonts", ".local/share/fonts"] {
                if let Ok(rd) = std::fs::read_dir(home.join(dir)) {
                    for e in rd.flatten() {
                        let n = e.file_name().to_string_lossy().to_lowercase();
                        if (n.contains("cjk") || n.contains("kr") || n.contains("korean") || n.contains("nanum"))
                            && (n.ends_with(".otf") || n.ends_with(".ttf") || n.ends_with(".ttc"))
                        {
                            out.push(e.path());
                        }
                    }
                }
            }
        }
    }
    out
}

/// 글꼴을 등록하고 로그에 남길 문장을 돌려준다
pub fn install(ctx: &egui::Context) -> String {
    for path in candidates() {
        let Ok(bytes) = std::fs::read(&path) else { continue };
        if !has_hangul(&bytes) {
            continue;
        }
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert("korean".to_owned(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .push("korean".to_owned()); // 영문·기호는 기본 글꼴, 한글만 이 글꼴 (맑은 고딕의 \ → ₩ 방지)
        fonts
            .families
            .entry(egui::FontFamily::Monospace)
            .or_default()
            .push("korean".to_owned());
        ctx.set_fonts(fonts);
        return tf!("글꼴: {}", "Font: {}", path.display());
    }
    t("한글 글꼴을 찾지 못했습니다. 한글이 네모로 보이면 Noto Sans CJK 글꼴을 설치하십시오.", "No Korean font found. If Korean text shows as boxes, install the Noto Sans CJK font.").into()
}
