//! 실제 GitHub 릴리스로 업데이트 받기·바꾸기를 시험한다 (인터넷 필요, 기본으로는 건너뜀).
//! 실행: cargo test --test update_live -- --ignored
use savedeck::update::{download, fetch_latest, install};
use sha2::{Digest, Sha256};
use std::fs;

#[test]
#[ignore]
fn download_and_replace_from_latest_release() {
    let dir = tempfile::tempdir().unwrap();
    let target = if cfg!(windows) {
        dir.path().join("SaveDeck.exe")
    } else {
        dir.path().join("SaveDeck-x86_64.AppImage")
    };
    fs::write(&target, b"old version").unwrap();
    // 리눅스: AppImage 로 실행 중인 것처럼 해서 AppImage 파일을 고르게 한다
    #[cfg(not(windows))]
    std::env::set_var("APPIMAGE", &target);

    let rel = fetch_latest().expect("latest release");
    let want = if cfg!(windows) { "SaveDeck.exe" } else { "SaveDeck-x86_64.AppImage" };
    assert_eq!(rel.asset_name, want);
    assert!(rel.sha256.is_some(), "GitHub should give a sha256 digest");

    let last = std::cell::Cell::new(0u64);
    let new = download(&rel, &target, &|got, _| last.set(got)).expect("download");
    assert_eq!(last.get(), rel.asset_size);
    assert!(new.is_file());

    install(&target).expect("install");
    let bytes = fs::read(&target).unwrap();
    assert_eq!(bytes.len() as u64, rel.asset_size);
    assert_eq!(hex::encode(Sha256::digest(&bytes)), rel.sha256.unwrap());
    assert!(!new.exists(), "the .new file should be gone after install");
    #[cfg(windows)]
    {
        // 기존 파일은 .old 로 남고, 다음 실행 때 지워진다
        let old = dir.path().join("SaveDeck.exe.old");
        assert_eq!(fs::read(&old).unwrap(), b"old version");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&target).unwrap().permissions().mode() & 0o111, 0o111, "must stay executable");
    }
}
