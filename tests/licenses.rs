//! `THIRD-PARTY-LICENSES.txt`가 지금 의존성과 맞는지 본다. 실패하면 `tools/third-party-licenses.py`를 실행한다

use sha2::{Digest, Sha256};
use std::path::Path;

#[test]
fn crate_notices_match_the_dependencies() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let lock = std::fs::read_to_string(root.join("Cargo.lock")).unwrap();
    let lock: toml::Value = toml::from_str(&lock).unwrap();
    let mut deps: Vec<String> = lock["package"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p.get("source").is_some())
        .map(|p| {
            let s = |k: &str| p[k].as_str().unwrap();
            format!("{} {}", s("name"), s("version"))
        })
        .collect();
    deps.sort();
    let digest: String = Sha256::digest(deps.join("\n"))
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let notices = std::fs::read_to_string(root.join("THIRD-PARTY-LICENSES.txt")).unwrap();
    assert!(
        notices.contains(&digest),
        "Cargo.lock의 의존성이 바뀌었다. tools/third-party-licenses.py로 THIRD-PARTY-LICENSES.txt를 다시 만든다"
    );
}
