//! TCP 프레이밍: [4바이트 길이(빅엔디언)][JSON 헤더] 뒤에 필요하면 파일 바이트가 이어진다.
use crate::files::{append_suffix, discard_staged, resolve, FileEntry, Staged, CHUNK, TMP_SUFFIX};
use crate::projects::Project;
use anyhow::{anyhow, bail, Result};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::path::PathBuf;

pub const MAX_HEADER: usize = 64 * 1024 * 1024;

fn read_exact<R: Read>(r: &mut R, buf: &mut [u8]) -> Result<()> {
    r.read_exact(buf).map_err(|e| {
        if e.kind() == ErrorKind::UnexpectedEof {
            anyhow!(crate::i18n::t("연결이 끊어졌습니다", "Connection lost"))
        } else {
            e.into()
        }
    })
}

pub fn send_msg<W: Write>(w: &mut W, v: &Value) -> Result<()> {
    let payload = serde_json::to_vec(v)?;
    w.write_all(&(payload.len() as u32).to_be_bytes())?;
    w.write_all(&payload)?;
    w.flush()?;
    Ok(())
}

pub fn recv_msg<R: Read>(r: &mut R) -> Result<Value> {
    let mut head = [0u8; 4];
    read_exact(r, &mut head)?;
    let size = u32::from_be_bytes(head) as usize;
    if size > MAX_HEADER {
        bail!(crate::i18n::t("헤더가 너무 큽니다", "Header too large"));
    }
    let mut body = vec![0u8; size];
    read_exact(r, &mut body)?;
    Ok(serde_json::from_slice(&body)?)
}

pub fn send_files<W: Write>(
    w: &mut W,
    project: &Project,
    files: &[FileEntry],
    progress: &mut dyn FnMut(u64, u64),
) -> Result<()> {
    let total: u64 = files.iter().map(|f| f.size).sum();
    let mut done = 0u64;
    let mut buf = vec![0u8; CHUNK];
    for f in files {
        let mut fh = fs::File::open(resolve(project, &f.path)?)?;
        let mut remaining = f.size;
        while remaining > 0 {
            let want = remaining.min(CHUNK as u64) as usize;
            let n = fh.read(&mut buf[..want])?;
            if n == 0 {
                bail!(crate::tf!("전송 중 파일이 변경됨: {}", "File changed during transfer: {}", f.path));
            }
            w.write_all(&buf[..n])?;
            remaining -= n as u64;
            done += n as u64;
            progress(done, total);
        }
    }
    w.flush()?;
    Ok(())
}

/// 파일을 임시 경로로 받아 해시를 검증한다. 실패하면 받은 임시 파일을 모두 지운다.
pub fn recv_files<R: Read>(
    r: &mut R,
    project: &Project,
    files: &[FileEntry],
    progress: &mut dyn FnMut(u64, u64),
) -> Result<Vec<Staged>> {
    let total: u64 = files.iter().map(|f| f.size).sum();
    let mut done = 0u64;
    let mut buf = vec![0u8; CHUNK];
    let mut staged: Vec<Staged> = Vec::new();
    let mut current: Option<PathBuf> = None;

    let result = (|| -> Result<()> {
        for f in files {
            let dest = resolve(project, &f.path)?;
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)?;
            }
            let tmp = append_suffix(&dest, TMP_SUFFIX);
            current = Some(tmp.clone());
            let mut out = fs::File::create(&tmp)?;
            let mut hasher = Sha256::new();
            let mut remaining = f.size;
            while remaining > 0 {
                let want = remaining.min(CHUNK as u64) as usize;
                let n = r.read(&mut buf[..want])?;
                if n == 0 {
                    bail!(crate::i18n::t("연결이 끊어졌습니다", "Connection lost"));
                }
                out.write_all(&buf[..n])?;
                hasher.update(&buf[..n]);
                remaining -= n as u64;
                done += n as u64;
                progress(done, total);
            }
            drop(out);
            if hex::encode(hasher.finalize()) != f.sha256 {
                bail!(crate::tf!("해시 불일치: {}", "Hash mismatch: {}", f.path));
            }
            staged.push(Staged { tmp, dest, info: f.clone() });
            current = None;
        }
        Ok(())
    })();

    if let Err(e) = result {
        discard_staged(&staged);
        if let Some(t) = current {
            let _ = fs::remove_file(t);
        }
        return Err(e);
    }
    Ok(staged)
}
