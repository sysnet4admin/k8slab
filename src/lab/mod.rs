//! k8slab의 실습 환경 모델. 베이그런트의 개념(provider, forwarded_port 등)이 아니라 k8slab의 개념으로 둔다.
//! k8slabfile(`k8slabfile.rs`)과 Vagrantfile(`from_vagrant.rs`)은 모두 이 모델로 바뀐다. Vagrantfile을
//! k8slabfile로 옮기는 것은 `convert.rs`다. Vagrantfile 해석을 지울 때 `from_vagrant.rs`와 `convert.rs`도 지우면
//! 나머지는 그대로 남는다.
//!
//! 추가 디스크와 프로비저닝의 reboot는 두지 않는다. 대상 Vagrantfile 중 이것을 사용하는 것이 없다.

mod convert;
mod from_vagrant;
mod k8slabfile;
mod placeholder;

pub use convert::convert;
pub use from_vagrant::from_vagrantfile;
pub use k8slabfile::parse;

use std::collections::{BTreeMap, HashSet};
use std::net::Ipv4Addr;

/// 지원하는 box. CentOS box는 지원하지 않는다
pub const BOX: &str = "sysnet4admin/Ubuntu-k8s";

/// 실습 폴더 1개의 VM 묶음. 경로는 모두 그 폴더 기준이다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lab {
    /// box 이름. 지금은 [`BOX`]만 지원한다
    pub box_name: String,
    /// box 카탈로그 주소. 없으면 box 이름으로 찾는다(정하는 것은 up의 몫)
    pub box_url: Option<String>,
    /// box 버전. 없으면 최신
    pub box_version: Option<String>,
    /// VirtualBox 그룹. 모든 노드가 같은 그룹에 들어간다
    pub group: Option<String>,
    pub nodes: Vec<Node>,
    /// `up` 첫 줄에 보일 실습 이름
    pub title: Shown<Option<String>>,
}

/// `up` 화면에만 사용하는 정보. 같은 실습 환경인지 비교할 때(`convert --check` 등)는 보지 않는다
#[derive(Debug, Clone, Default)]
pub struct Shown<T>(pub T);

impl<T> PartialEq for Shown<T> {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl<T> Eq for Shown<T> {}

/// 노드 1대의 화면용 정보
#[derive(Debug, Clone, Default)]
pub struct NodeView {
    /// 노드가 끝났을 때 다른 노드가 남아 있으면 보여 줄 안내
    pub note: Option<String>,
    /// 프로비저닝 항목마다 (제목, 보통 걸리는 초)
    pub steps: Vec<(Option<String>, Option<u32>)>,
}

/// VM 1대
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    /// k8slab 명령에서 부르는 이름(`k8slab ssh <name>`)
    pub name: String,
    /// VirtualBox에 보이는 VM 이름. 강의 영상과 같아야 한다
    pub vm_name: Option<String>,
    pub hostname: Option<String>,
    /// 없으면 box의 기본값
    pub cpus: Option<u32>,
    /// MB. 없으면 box의 기본값
    pub memory: Option<u32>,
    /// 호스트 전용 네트워크에서 사용하는 고정 IP
    pub ip: Option<Ipv4Addr>,
    /// 게스트 22번으로 포워딩하는 호스트 포트. 없으면 2222부터 빈 포트를 찾는다.
    /// 다른 프로그램이 사용하고 있으면 베이그런트의 auto_correct처럼 바꾸고 알린다
    pub ssh_port: Option<u16>,
    /// 적힌 순서대로 실행한다
    pub provision: Vec<Provision>,
    pub view: Shown<NodeView>,
}

/// 프로비저닝 한 단계
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Provision {
    /// 셸 스크립트 파일을 root로 실행한다. env 값 안의 `$PATH` 같은 변수는 게스트 셸이 펼친다
    Script {
        path: String,
        args: Vec<String>,
        env: BTreeMap<String, String>,
    },
    /// 셸 명령 한 줄을 root로 실행한다
    Inline { command: String },
    /// 호스트 파일을 게스트로 복사한다. `to`가 상대 경로이면 SSH 사용자(vagrant)의 홈 기준이다
    Copy { source: String, to: String },
}

impl Lab {
    /// 실행할 수 있는 모델인지 확인한다. k8slabfile을 읽을 때와 Vagrantfile을 바꿀 때 모두 부른다.
    pub fn validate(&self) -> Result<(), String> {
        if self.nodes.is_empty() {
            return Err("no nodes".into());
        }
        let lab_strings = [
            ("box", Some(&self.box_name)),
            ("box_url", self.box_url.as_ref()),
            ("box_version", self.box_version.as_ref()),
        ];
        for (k, v) in lab_strings {
            if v.is_some_and(|v| v.is_empty()) {
                return Err(format!("[lab] {k}: must not be empty"));
            }
        }
        if self.box_name != BOX {
            return Err(format!(
                "unsupported box: {} (only {BOX} is supported)",
                self.box_name
            ));
        }
        if let Some(g) = &self.group {
            if !g.starts_with('/') {
                return Err(format!("group must start with /: {g:?}"));
            }
        }
        let mut names = HashSet::new();
        let mut vm_names = HashSet::new();
        let mut ips = HashSet::new();
        let mut ports = HashSet::new();
        for n in &self.nodes {
            if n.name.is_empty() {
                return Err("a node has an empty name".into());
            }
            if !names.insert(&n.name) {
                return Err(format!("duplicate node name: {}", n.name));
            }
            if let Some(v) = &n.vm_name {
                if !vm_names.insert(v) {
                    return Err(format!("duplicate vm_name: {v}"));
                }
            }
            if let Some(ip) = n.ip {
                if !ips.insert(ip) {
                    return Err(format!("duplicate ip: {ip}"));
                }
            }
            if let Some(p) = n.ssh_port {
                if p == 0 {
                    return Err(format!("{}: ssh_port cannot be 0", n.name));
                }
                if !ports.insert(p) {
                    return Err(format!("duplicate ssh_port: {p}"));
                }
            }
            if n.cpus == Some(0) || n.memory == Some(0) {
                return Err(format!("{}: cpus and memory cannot be 0", n.name));
            }
            if n.vm_name.as_ref().is_some_and(|v| v.is_empty())
                || n.hostname.as_ref().is_some_and(|v| v.is_empty())
            {
                return Err(format!("{}: vm_name and hostname cannot be empty", n.name));
            }
            for (i, p) in n.provision.iter().enumerate() {
                let empty = match p {
                    Provision::Script { path, env, .. } => {
                        path.is_empty() || env.keys().any(|k| k.is_empty())
                    }
                    Provision::Inline { command } => command.is_empty(),
                    Provision::Copy { source, to } => source.is_empty() || to.is_empty(),
                };
                if empty {
                    return Err(format!(
                        "node {}, provision #{}: path, command and env names cannot be empty",
                        n.name,
                        i + 1
                    ));
                }
            }
        }
        Ok(())
    }
}

/// 모델 2개에서 처음 다른 곳을 찾는다. `a`와 `b`는 각각 어디서 읽었는지 적은 이름이다.
/// 노드 순서와 프로비저닝 순서도 비교한다(실행 순서가 달라지므로). 필드를 하나씩 비교해 위치를 알리고
/// 비교 목록에 없는 필드가 생겨도 놓치지 않도록 마지막에 모델 전체를 비교한다.
pub fn first_diff(a_name: &str, a: &Lab, b_name: &str, b: &Lab) -> Option<String> {
    let field = |what: &str, x: String, y: String| {
        (x != y).then(|| format!("{what}: {a_name}={x}, {b_name}={y}"))
    };
    let lab_fields = [
        (
            "box",
            show_str(&Some(a.box_name.clone())),
            show_str(&Some(b.box_name.clone())),
        ),
        ("box_url", show_str(&a.box_url), show_str(&b.box_url)),
        (
            "box_version",
            show_str(&a.box_version),
            show_str(&b.box_version),
        ),
        ("group", show_str(&a.group), show_str(&b.group)),
    ];
    for (k, x, y) in lab_fields {
        if let Some(d) = field(&format!("[lab] {k}"), x, y) {
            return Some(d);
        }
    }
    let names = |l: &Lab| l.nodes.iter().map(|n| n.name.clone()).collect::<Vec<_>>();
    if names(a) != names(b) {
        return Some(format!(
            "node list or order: {a_name}={:?}, {b_name}={:?}",
            names(a),
            names(b)
        ));
    }
    for (x, y) in a.nodes.iter().zip(&b.nodes) {
        let fields = [
            ("vm_name", show_str(&x.vm_name), show_str(&y.vm_name)),
            ("hostname", show_str(&x.hostname), show_str(&y.hostname)),
            ("cpus", show(&x.cpus), show(&y.cpus)),
            ("memory", show(&x.memory), show(&y.memory)),
            ("ip", show(&x.ip), show(&y.ip)),
            ("ssh_port", show(&x.ssh_port), show(&y.ssh_port)),
        ];
        for (k, p, q) in fields {
            if let Some(d) = field(&format!("node {}, {k}", x.name), p, q) {
                return Some(d);
            }
        }
        let max = x.provision.len().max(y.provision.len());
        for i in 0..max {
            let p = x
                .provision
                .get(i)
                .map_or("none".into(), k8slabfile::provision_inline);
            let q = y
                .provision
                .get(i)
                .map_or("none".into(), k8slabfile::provision_inline);
            if let Some(d) = field(&format!("node {}, provision #{}", x.name, i + 1), p, q) {
                return Some(d);
            }
        }
    }
    (a != b).then(|| {
        format!("{a_name} and {b_name} give different models (could not find where they differ)")
    })
}

fn show<T: ToString>(v: &Option<T>) -> String {
    v.as_ref().map_or("none".into(), |v| v.to_string())
}

fn show_str(v: &Option<String>) -> String {
    v.as_ref().map_or("none".into(), |v| format!("{v:?}"))
}
