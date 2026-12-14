//! Vagrantfile 해석 결과(`vagrantfile::plan`의 JSON)를 모델로 바꾼다. 호환 기능이라 Vagrantfile 해석을
//! 지울 때 이 파일도 같이 지운다.
//!
//! 엄격하게 바꾼다. 모델에 옮길 곳이 없는 설정은 조용히 버리지 않고 오류로 알린다. 의도해서 버리는 것은
//! 아래 목록뿐이다.
//! - forwarded_port의 auto_correct, id: k8slab은 SSH 포트가 겹치면 항상 바꾸고 알린다
//! - 꺼 둔(disabled) synced_folder: k8slab은 공유 폴더를 만들지 않는다
//! - synced_folder 설정이 아예 없을 때 베이그런트가 만드는 `/vagrant` 공유(2판 책 2.1.3): 같은 이유다
//! - vmware_desktop 설정: VirtualBox 설정이 없을 때 CPU와 메모리만 사용한다. 키는 항상 확인한다
//!
//! 해석기(`src/vagrantfile/`, `tools/oracle.rb`)는 `config.vm` 밖의 설정(`config.ssh` 등)과 define의 옵션을
//! 기록하지 않는다. 대상 Vagrantfile 중 이것을 사용하는 것은 없다.

use super::{first_diff, Lab, Node, Provision};
use crate::vagrantfile;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::net::Ipv4Addr;

/// Vagrantfile 내용을 모델로 바꾼다. `convert`와 `convert --check`가 이 함수를 사용한다. `up`도 이 함수를
/// 사용해야 k8slabfile로 만들 때와 같은 결과가 나온다.
///
/// k8slab은 arm64와 x86_64에서 같은 VirtualBox 설정을 사용하므로 아키텍처마다 해석해 1개로 합친다.
/// 대상 Vagrantfile 중 `if ARCH == "arm64"` 분기는 arm64에서 VMware 설정만 남기는데, 그 VM에는
/// VirtualBox 이름과 그룹이 없다. 그래서 한쪽에만 있는 vm_name과 group은 있는 쪽 값을 사용한다. 그 밖의
/// 차이는 1개로 정할 수 없으므로 오류다. 돌려주는 문자열 목록은 사용자에게 알릴 내용이다.
pub fn from_vagrantfile(src: &str) -> Result<(Lab, Vec<String>), String> {
    let arm = from_plan(&vagrantfile::plan(src, "arm64")?).map_err(|e| format!("[arm64] {e}"))?;
    let x86 = from_plan(&vagrantfile::plan(src, "x86_64")?).map_err(|e| format!("[x86_64] {e}"))?;
    merge(arm, x86)
}

/// arm64와 x86_64의 결과를 1개로 합친다. 한쪽에만 있는 vm_name과 group은 있는 쪽 값으로 양쪽을 채운다.
/// 양쪽에 다른 값이 있거나 그 밖의 필드가 다르면 오류다.
fn merge(mut arm: Lab, mut x86: Lab) -> Result<(Lab, Vec<String>), String> {
    let mut notes = Vec::new();
    let mut fill =
        |what: &str, a: &mut Option<String>, x: &mut Option<String>| match (a.as_ref(), x.as_ref())
        {
            (None, Some(v)) => {
                notes.push(format!(
                    "the arm64 result has no {what}; using the x86_64 value: {v}"
                ));
                *a = x.clone();
            }
            (Some(v), None) => {
                notes.push(format!(
                    "the x86_64 result has no {what}; using the arm64 value: {v}"
                ));
                *x = a.clone();
            }
            _ => {}
        };
    fill("VirtualBox group", &mut arm.group, &mut x86.group);
    if arm.nodes.len() == x86.nodes.len() {
        for (a, x) in arm.nodes.iter_mut().zip(x86.nodes.iter_mut()) {
            if a.name == x.name {
                let what = format!("VM name for {}", a.name);
                fill(&what, &mut a.vm_name, &mut x.vm_name);
            }
        }
    }
    if let Some(d) = first_diff("arm64", &arm, "x86_64", &x86) {
        return Err(format!(
            "the arm64 and x86_64 results differ and cannot be merged. {d}"
        ));
    }
    arm.validate()?;
    Ok((arm, notes))
}

/// 한 아키텍처의 해석 결과(oracle과 같은 모양의 JSON)를 모델로 바꾼다
pub(crate) fn from_plan(plan: &Value) -> Result<Lab, String> {
    let machines = plan
        .get("machines")
        .and_then(Value::as_array)
        .ok_or("the parse result has no machines")?;
    if machines.is_empty() {
        return Err("no VMs are defined".into());
    }
    let mut parts = Vec::new();
    for m in machines {
        let name = m.get("name").and_then(Value::as_str).unwrap_or("?");
        parts.push(machine(m).map_err(|e| format!("VM {name}: {e}"))?);
    }
    let first = &parts[0];
    for p in &parts[1..] {
        if p.image != first.image {
            return Err(format!(
                "box settings differ between VMs: {} and {}",
                first.node.name, p.node.name
            ));
        }
        if p.group != first.group {
            let no_vb: Vec<_> = [first, p]
                .iter()
                .filter(|x| !x.virtualbox)
                .map(|x| x.node.name.as_str())
                .collect();
            let why = match no_vb.len() {
                0 => String::new(),
                1 => format!(" (VM without VirtualBox settings: {})", no_vb[0]),
                _ => format!(" (VMs without VirtualBox settings: {})", no_vb.join(", ")),
            };
            return Err(format!(
                "VirtualBox groups differ between VMs: {} and {}{why}",
                first.node.name, p.node.name
            ));
        }
    }
    let (box_name, box_url, box_version) = first.image.clone();
    let lab = Lab {
        box_name,
        box_url,
        box_version,
        group: first.group.clone(),
        nodes: parts.into_iter().map(|p| p.node).collect(),
        title: Default::default(),
    };
    lab.validate()?;
    Ok(lab)
}

/// VM 1대에서 나온 값. box와 그룹은 랩마다 1개뿐이라 모은 뒤 같은지 확인한다.
struct Parts {
    node: Node,
    image: (String, Option<String>, Option<String>),
    group: Option<String>,
    /// VirtualBox 설정이 있었는지. 그룹이 다를 때 이유를 알리는 데 사용한다
    virtualbox: bool,
}

fn machine(m: &Value) -> Result<Parts, String> {
    let m = obj(m, "VM")?;
    only_keys(
        m,
        &[
            "name",
            "box",
            "box_url",
            "box_version",
            "hostname",
            "networks",
            "synced_folders",
            "providers",
            "provisions",
        ],
        "VM settings",
    )?;
    let name = string(m.get("name"), "name")?.ok_or("name is missing")?;
    let box_name = string(m.get("box"), "box")?.ok_or("box is missing")?;
    let box_url = string(m.get("box_url"), "box_url")?;
    let box_version = string(m.get("box_version"), "box_version")?;
    let hostname = string(m.get("hostname"), "hostname")?;

    let (ip, ssh_port) = networks(list(m.get("networks"), "networks")?)?;
    for f in list(m.get("synced_folders"), "synced_folders")? {
        let f = obj(f, "synced_folder")?;
        only_keys(f, &["src", "dst", "disabled"], "synced_folder")?;
        if f.get("disabled") != Some(&Value::Bool(true)) {
            return Err(
                "synced folders (synced_folder) are not supported; only disabled: true is accepted"
                    .into(),
            );
        }
    }
    let (vm_name, group, cpus, memory, virtualbox) = providers(m.get("providers"))?;
    let provision = list(m.get("provisions"), "provisions")?
        .iter()
        .enumerate()
        .map(|(i, p)| provision(p).map_err(|e| format!("provision #{}: {e}", i + 1)))
        .collect::<Result<Vec<_>, _>>()?;

    Ok(Parts {
        node: Node {
            name,
            vm_name,
            hostname,
            cpus,
            memory,
            ip,
            ssh_port,
            provision,
            view: Default::default(),
        },
        image: (box_name, box_url, box_version),
        group,
        virtualbox,
    })
}

/// private_network(고정 IP) 1개와 게스트 22번 forwarded_port 1개까지만 다룬다
fn networks(nets: &[Value]) -> Result<(Option<Ipv4Addr>, Option<u16>), String> {
    let mut ip = None;
    let mut port = None;
    for n in nets {
        let n = obj(n, "network")?;
        match n.get("type").and_then(Value::as_str) {
            Some("private_network") => {
                only_keys(n, &["type", "ip"], "private_network")?;
                let s = string(n.get("ip"), "ip")?.ok_or("private_network has no ip")?;
                let v = s
                    .parse::<Ipv4Addr>()
                    .map_err(|_| format!("ip is not an IPv4 address: {s:?}"))?;
                if ip.replace(v).is_some() {
                    return Err("only one private_network is supported".into());
                }
            }
            Some("forwarded_port") => {
                only_keys(
                    n,
                    &["type", "guest", "host", "auto_correct", "id"],
                    "forwarded_port",
                )?;
                if n.get("guest").and_then(Value::as_i64) != Some(22) {
                    return Err("port forwarding is supported only for guest port 22 (SSH)".into());
                }
                if let Some(id) = n.get("id") {
                    if id.as_str() != Some("ssh") {
                        return Err(format!(
                            "the id of the SSH port forwarding must be \"ssh\": {id}"
                        ));
                    }
                }
                let host = n
                    .get("host")
                    .and_then(Value::as_i64)
                    .and_then(|h| u16::try_from(h).ok())
                    .filter(|h| *h > 0)
                    .ok_or("the host of forwarded_port is not a port number")?;
                if port.replace(host).is_some() {
                    return Err("more than one SSH port forwarding is defined".into());
                }
            }
            other => return Err(format!("unsupported network: {other:?}")),
        }
    }
    Ok((ip, port))
}

/// vm_name, group, cpus, memory, VirtualBox 설정이 있었는지
type ProviderValues = (
    Option<String>,
    Option<String>,
    Option<u32>,
    Option<u32>,
    bool,
);

/// VirtualBox 설정을 사용한다. 없으면 VMware 설정의 CPU와 메모리만 사용한다(arm64 분기가 남긴 VM).
/// VMware 설정은 사용하지 않을 때도 키를 확인한다.
fn providers(p: Option<&Value>) -> Result<ProviderValues, String> {
    let p = match p {
        Some(v) => obj(v, "providers")?,
        None => return Ok((None, None, None, None, false)),
    };
    only_keys(p, &["virtualbox", "vmware_desktop"], "provider")?;
    let vmware = match p.get("vmware_desktop") {
        Some(vm) => {
            let vm = obj(vm, "vmware_desktop")?;
            only_keys(
                vm,
                &["cpus", "memory", "gui", "customize"],
                "vmware_desktop settings",
            )?;
            if !list(vm.get("customize"), "customize")?.is_empty() {
                return Err("customize in vmware_desktop cannot be converted".into());
            }
            Some((
                count(vm.get("cpus"), "cpus")?,
                count(vm.get("memory"), "memory")?,
            ))
        }
        None => None,
    };
    if let Some(vb) = p.get("virtualbox") {
        let vb = obj(vb, "virtualbox")?;
        only_keys(
            vb,
            &["name", "cpus", "memory", "customize"],
            "virtualbox settings",
        )?;
        let mut group = None;
        for c in list(vb.get("customize"), "customize")? {
            let c: Vec<_> = c
                .as_array()
                .into_iter()
                .flatten()
                .map(Value::as_str)
                .collect();
            match c.as_slice() {
                [Some("modifyvm"), Some(":id"), Some("--groups"), Some(g)] => {
                    if group.replace(g.to_string()).is_some() {
                        return Err("--groups appears more than once".into());
                    }
                }
                _ => return Err(format!("unsupported customize: {c:?}")),
            }
        }
        return Ok((
            string(vb.get("name"), "name")?,
            group,
            count(vb.get("cpus"), "cpus")?,
            count(vb.get("memory"), "memory")?,
            true,
        ));
    }
    let (cpus, memory) = vmware.unwrap_or((None, None));
    Ok((None, None, cpus, memory, false))
}

fn provision(p: &Value) -> Result<Provision, String> {
    let p = obj(p, "provision")?;
    match p.get("type").and_then(Value::as_str) {
        Some("shell") => {
            only_keys(
                p,
                &["type", "path", "inline", "args", "env"],
                "shell provision",
            )?;
            let path = string(p.get("path"), "path")?;
            let inline = string(p.get("inline"), "inline")?;
            match (path, inline) {
                (Some(path), None) => {
                    let args = list(p.get("args"), "args")?
                        .iter()
                        .map(|a| {
                            a.as_str()
                                .map(String::from)
                                .ok_or("args has a value that is not a string")
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    let mut env = BTreeMap::new();
                    if let Some(e) = p.get("env") {
                        for (k, v) in obj(e, "env")? {
                            let v = v.as_str().ok_or("env has a value that is not a string")?;
                            env.insert(k.clone(), v.to_string());
                        }
                    }
                    Ok(Provision::Script { path, args, env })
                }
                (None, Some(command)) => {
                    if p.contains_key("args") || p.contains_key("env") {
                        return Err("args or env with inline is not supported".into());
                    }
                    Ok(Provision::Inline { command })
                }
                _ => Err("shell provision needs exactly one of path and inline".into()),
            }
        }
        Some("file") => {
            only_keys(p, &["type", "source", "destination"], "file provision")?;
            Ok(Provision::Copy {
                source: string(p.get("source"), "source")?.ok_or("file provision has no source")?,
                to: string(p.get("destination"), "destination")?
                    .ok_or("file provision has no destination")?,
            })
        }
        other => Err(format!("unsupported provision: {other:?}")),
    }
}

fn obj<'a>(v: &'a Value, what: &str) -> Result<&'a Map<String, Value>, String> {
    v.as_object()
        .ok_or_else(|| format!("{what} has an unexpected shape"))
}

fn list<'a>(v: Option<&'a Value>, what: &str) -> Result<&'a [Value], String> {
    match v {
        None => Ok(&[]),
        Some(v) => v
            .as_array()
            .map(Vec::as_slice)
            .ok_or_else(|| format!("{what} is not a list")),
    }
}

fn string(v: Option<&Value>, what: &str) -> Result<Option<String>, String> {
    match v {
        None => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(other) => Err(format!("{what} is not a string: {other}")),
    }
}

fn count(v: Option<&Value>, what: &str) -> Result<Option<u32>, String> {
    match v {
        None => Ok(None),
        Some(v) => v
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .map(Some)
            .ok_or_else(|| format!("{what} is not a non-negative integer: {v}")),
    }
}

/// 모르는 키가 있으면 오류다. `unsupported`는 oracle과 해석기가 다루지 못한 설정 호출을 적는 키다.
fn only_keys(m: &Map<String, Value>, allowed: &[&str], what: &str) -> Result<(), String> {
    for k in m.keys() {
        if k == "unsupported" {
            return Err(format!(
                "{what} has settings that k8slab does not handle: {}",
                m[k]
            ));
        }
        if !allowed.contains(&k.as_str()) {
            return Err(format!("{what}: {k} is not supported"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn vm(extra: Value) -> Value {
        let mut m = json!({
            "name": "cp", "box": "sysnet4admin/Ubuntu-k8s",
            "networks": [{"type": "private_network", "ip": "192.168.1.10"},
                         {"type": "forwarded_port", "guest": 22, "host": 60010, "auto_correct": true, "id": "ssh"}],
            "synced_folders": [{"src": "../data", "dst": "/vagrant", "disabled": true}],
            "providers": {"virtualbox": {"name": "cp(x)", "cpus": 2, "memory": 2048,
                          "customize": [["modifyvm", ":id", "--groups", "/g"]]}},
            "provisions": []
        });
        for (k, v) in extra.as_object().unwrap() {
            m[k] = v.clone();
        }
        json!({ "machines": [m] })
    }

    #[test]
    fn converts_a_typical_vm() {
        let lab = from_plan(&vm(json!({}))).unwrap();
        assert_eq!(lab.group.as_deref(), Some("/g"));
        let n = &lab.nodes[0];
        assert_eq!(n.vm_name.as_deref(), Some("cp(x)"));
        assert_eq!(
            (n.cpus, n.memory, n.ssh_port),
            (Some(2), Some(2048), Some(60010))
        );
    }

    fn err(extra: Value) -> String {
        from_plan(&vm(extra)).unwrap_err()
    }

    #[test]
    fn rejects_what_it_cannot_carry() {
        assert!(
            err(json!({"synced_folders": [{"src": ".", "dst": "/v", "disabled": false}]}))
                .contains("synced folders")
        );
        assert!(err(json!({"networks": [{"type": "public_network"}]})).contains("network"));
        assert!(
            err(json!({"networks": [{"type": "forwarded_port", "guest": 80, "host": 8080}]}))
                .contains("guest port 22")
        );
        assert!(err(json!({"unsupported": ["vm.disk"]})).contains("does not handle"));
        assert!(err(json!({"providers": {"virtualbox": {"customize": [["modifyvm", ":id", "--nested-hw-virt", "on"]]}}})).contains("customize"));
        assert!(
            err(json!({"provisions": [{"type": "shell", "path": "a.sh", "reboot": true}]}))
                .contains("reboot")
        );
        assert!(err(json!({"provisions": [{"type": "ansible"}]})).contains("ansible"));
    }

    #[test]
    fn merge_fills_only_the_missing_side() {
        let x86 = from_plan(&vm(json!({}))).unwrap();
        let mut arm = x86.clone();
        arm.group = None;
        arm.nodes[0].vm_name = None;
        let (lab, notes) = merge(arm, x86.clone()).unwrap();
        assert_eq!(lab, x86);
        assert_eq!(notes.len(), 2);
    }

    #[test]
    fn merge_rejects_conflicts() {
        let x86 = from_plan(&vm(json!({}))).unwrap();
        let mut arm = x86.clone();
        arm.nodes[0].vm_name = Some("다른 이름".into());
        assert!(merge(arm, x86.clone()).unwrap_err().contains("vm_name"));
        let mut arm = x86.clone();
        arm.group = Some("/other".into());
        assert!(merge(arm, x86.clone()).unwrap_err().contains("group"));
        let mut arm = x86.clone();
        arm.nodes[0].cpus = Some(8);
        assert!(merge(arm, x86).unwrap_err().contains("cpus"));
    }

    #[test]
    fn names_vm_without_virtualbox_when_groups_differ() {
        let mut plan = vm(json!({}));
        let mut other = plan["machines"][0].clone();
        other["name"] = json!("w1");
        other["providers"] = json!({"vmware_desktop": {"cpus": 1, "memory": 1024}});
        plan["machines"].as_array_mut().unwrap().push(other);
        let e = from_plan(&plan).unwrap_err();
        assert!(e.contains("VM without VirtualBox settings: w1"), "{e}");
    }

    #[test]
    fn checks_unused_vmware_block() {
        let e = err(json!({"providers": {
            "virtualbox": {"cpus": 1},
            "vmware_desktop": {"unsupported": ["vmx"]}}}));
        assert!(e.contains("does not handle"), "{e}");
    }

    #[test]
    fn vmware_only_vm_uses_cpus_and_memory() {
        let lab = from_plan(&vm(json!({"providers": {"vmware_desktop": {"gui": true, "cpus": 1, "memory": 2048, "customize": []}}}))).unwrap();
        let n = &lab.nodes[0];
        assert_eq!(
            (n.vm_name.as_deref(), n.cpus, n.memory),
            (None, Some(1), Some(2048))
        );
        assert_eq!(lab.group, None);
    }
}
