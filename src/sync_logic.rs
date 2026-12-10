//! 로컬/상대 상태를 비교해 할 일을 정한다.
use crate::files::Manifest;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Send,
    Receive,
    Same,
    Skip,
    Conflict,
    Mismatch,
}

impl Action {
    pub fn text(self) -> &'static str {
        use crate::i18n::t;
        match self {
            Action::Send => t("보내기", "Send"),
            Action::Receive => t("받기", "Receive"),
            Action::Same => t("동일 (변경 없음)", "Same (no changes)"),
            Action::Skip => t("양쪽 모두 세이브 없음", "No save on either side"),
            Action::Conflict => t(
                "충돌: 수정 시각이 같지만 내용이 다름 (건너뜀)",
                "Conflict: same modified time but different content (skipped)",
            ),
            Action::Mismatch => t("파일/폴더 타입이 달라 건너뜀", "File/folder type differs (skipped)"),
        }
    }
}

pub fn determine_action(local: &Manifest, remote: &Manifest) -> Action {
    if local.target_type != remote.target_type {
        return Action::Mismatch;
    }
    let l_has = local.file_count > 0;
    let r_has = remote.file_count > 0;
    match (l_has, r_has) {
        (false, false) => Action::Skip,
        (true, false) => Action::Send,
        (false, true) => Action::Receive,
        _ if local.digest == remote.digest => Action::Same,
        _ if local.last_modified > remote.last_modified => Action::Send,
        _ if remote.last_modified > local.last_modified => Action::Receive,
        _ => Action::Conflict,
    }
}
