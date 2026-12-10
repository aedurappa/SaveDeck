//! 한국어 / 영어 전환. 화면, 로그, 오류 메시지가 모두 이 설정을 따른다.
use std::sync::atomic::{AtomicBool, Ordering};

static ENGLISH: AtomicBool = AtomicBool::new(false);

pub fn set_english(v: bool) {
    ENGLISH.store(v, Ordering::Relaxed);
}

pub fn is_en() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}

/// 현재 언어에 맞는 문구
pub fn t(ko: &'static str, en: &'static str) -> &'static str {
    if is_en() { en } else { ko }
}

/// 설정에 언어가 없을 때: 운영체제 언어가 한국어면 한국어, 아니면 영어
pub fn system_prefers_english() -> bool {
    !sys_locale::get_locale()
        .map(|l| l.to_lowercase().starts_with("ko"))
        .unwrap_or(false)
}

/// 언어별 format!  예) tf!("[{}] 실패", "[{}] failed", name)
#[macro_export]
macro_rules! tf {
    ($ko:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        if $crate::i18n::is_en() { format!($en $(, $arg)*) } else { format!($ko $(, $arg)*) }
    };
}
