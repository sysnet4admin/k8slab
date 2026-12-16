//! 실습 폴더별 상태(`.k8slab/state.json`). 베이그런트의 `.vagrant/`와 같은 자리다.
//! 노드마다 VM 이름, VM UUID, 프로비저닝 상태를 둔다. SSH 포트는 VM의 포워딩 규칙에서 읽으므로 두지 않는다.

use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// 프로비저닝을 어디까지 했는지
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Provision {
    /// 아직 하지 않았다(`--no-provision`으로 부팅만 한 경우 포함)
    #[default]
    None,
    /// 시작했다. 도중에 실패했으면 다시 하지 않는다(베이그런트와 같다)
    Started,
    Done,
}

impl Provision {
    fn as_str(self) -> &'static str {
        match self {
            Provision::None => "none",
            Provision::Started => "started",
            Provision::Done => "done",
        }
    }

    fn parse(s: &str) -> Provision {
        match s {
            "started" => Provision::Started,
            "done" => Provision::Done,
            _ => Provision::None,
        }
    }
}

/// 노드 1대의 상태
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NodeState {
    /// VirtualBox의 VM 이름. 복제 직전에 적어 두어 복제 뒤 중단돼도 다음 실행에서 이 VM을 이어받는다
    pub vm: String,
    /// 비어 있으면 복제를 시작했지만 UUID를 아직 적지 못한 것이다
    pub uuid: String,
    pub provision: Provision,
    /// 앞 노드를 프로비저닝하는 동안 미리 켰고 아직 게스트 설정(호스트 이름, 고정 IP)을 하지 않았다. 그 사이 `up`이 멈췄으면
    /// 다음 `up`이 실행 중인 이 VM을 설정부터 한다
    pub early: bool,
}

/// 폴더 1개의 상태
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct State {
    pub nodes: BTreeMap<String, NodeState>,
}

fn dir_of(lab: &Path) -> PathBuf {
    lab.join(".k8slab")
}

/// `.k8slab/`을 만든다. 안에 모든 파일을 무시하는 `.gitignore`도 둔다(강의 저장소는 `.vagrant/`만 무시한다)
pub fn ensure_dir(lab: &Path) -> Result<PathBuf, String> {
    let dir = dir_of(lab);
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("failed to create {}: {e}", dir.display()))?;
    let ignore = dir.join(".gitignore");
    if !ignore.exists() {
        std::fs::write(&ignore, "*\n")
            .map_err(|e| format!("failed to write {}: {e}", ignore.display()))?;
    }
    Ok(dir)
}

impl State {
    /// 없으면 빈 상태
    pub fn load(lab: &Path) -> Result<State, String> {
        let path = dir_of(lab).join("state.json");
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(State::default()),
            Err(e) => return Err(format!("failed to read {}: {e}", path.display())),
        };
        let v: Value = serde_json::from_str(&text)
            .map_err(|e| format!("failed to parse {}: {e}", path.display()))?;
        let mut nodes = BTreeMap::new();
        if let Some(m) = v.get("nodes").and_then(Value::as_object) {
            for (name, n) in m {
                nodes.insert(
                    name.clone(),
                    NodeState {
                        vm: n
                            .get("vm")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        uuid: n
                            .get("uuid")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        provision: Provision::parse(
                            n.get("provision").and_then(Value::as_str).unwrap_or(""),
                        ),
                        early: n.get("early").and_then(Value::as_bool).unwrap_or(false),
                    },
                );
            }
        }
        Ok(State { nodes })
    }

    /// 저장한다
    pub fn save(&self, lab: &Path) -> Result<(), String> {
        let dir = ensure_dir(lab)?;
        let mut nodes = Map::new();
        for (name, n) in &self.nodes {
            let mut v = json!({ "vm": n.vm, "uuid": n.uuid, "provision": n.provision.as_str() });
            if n.early {
                v["early"] = json!(true);
            }
            nodes.insert(name.clone(), v);
        }
        let text = serde_json::to_string_pretty(&json!({ "nodes": nodes })).unwrap() + "\n";
        let path = dir.join("state.json");
        std::fs::write(&path, text).map_err(|e| format!("failed to write {}: {e}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_and_loads() {
        let lab = std::env::temp_dir().join(format!("k8slab-state-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&lab);
        std::fs::create_dir_all(&lab).unwrap();
        assert_eq!(State::load(&lab).unwrap(), State::default());
        let mut s = State::default();
        s.nodes.insert(
            "cp".into(),
            NodeState {
                vm: "cp(lab)".into(),
                uuid: "u-1".into(),
                provision: Provision::Started,
                early: false,
            },
        );
        s.save(&lab).unwrap();
        assert_eq!(State::load(&lab).unwrap(), s);
        assert_eq!(
            std::fs::read_to_string(lab.join(".k8slab/.gitignore")).unwrap(),
            "*\n"
        );
        std::fs::remove_dir_all(&lab).unwrap();
    }
}
