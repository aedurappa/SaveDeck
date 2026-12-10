//! 같은 PC의 두 인스턴스가 서로를 찾는지 (UDP 브로드캐스트, 테스트 전용 포트)
use savedeck::discovery::Discovery;
use std::time::{Duration, Instant};

#[test]
fn two_instances_find_each_other() {
    let a = Discovery::start_on(50911, 61001);
    let b = Discovery::start_on(50911, 61002);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let pa = a.peers();
        let pb = b.peers();
        if pa.iter().any(|p| p.port == 61002) && pb.iter().any(|p| p.port == 61001) {
            break;
        }
        assert!(Instant::now() < deadline, "not found: a={pa:?} b={pb:?}");
        std::thread::sleep(Duration::from_millis(200));
    }
}
