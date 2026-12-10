//! 언어 전환: 같은 메시지가 설정에 따라 한국어/영어로 나오는지
use savedeck::files::safe_join;
use savedeck::i18n::set_english;
use savedeck::sync_logic::Action;
use std::path::Path;

#[test]
fn messages_follow_language() {
    set_english(false);
    assert_eq!(Action::Send.text(), "보내기");
    assert!(safe_join(Path::new("/a"), "../x").unwrap_err().to_string().contains("허용되지 않은 경로"));

    set_english(true);
    assert_eq!(Action::Send.text(), "Send");
    assert_eq!(Action::Same.text(), "Same (no changes)");
    assert!(safe_join(Path::new("/a"), "../x").unwrap_err().to_string().contains("Path not allowed"));
    set_english(false);
}
