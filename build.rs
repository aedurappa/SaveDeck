// 윈도우용 빌드일 때 exe 아이콘을 넣는다 (mingw windres 사용, 실패하면 아이콘 없이 진행)
use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let ico = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("assets/icon.ico");
    let rc = out.join("icon.rc");
    let obj = out.join("icon_res.o");
    let ico_str = ico.display().to_string().replace('\\', "/");
    if fs::write(&rc, format!("1 ICON \"{ico_str}\"\n")).is_err() {
        return;
    }
    let windres = env::var("WINDRES").unwrap_or_else(|_| "x86_64-w64-mingw32-windres".into());
    let ok = Command::new(windres)
        .arg(&rc)
        .args(["-O", "coff", "-o"])
        .arg(&obj)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if ok {
        println!("cargo:rustc-link-arg-bins={}", obj.display());
    } else {
        println!("cargo:warning=windres not available: exe icon skipped");
    }
}
