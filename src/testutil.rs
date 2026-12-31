//! 시험에서 함께 사용하는 가짜 VBoxManage, 가짜 SSH 연결, 실습 폴더

use crate::guest::{self, Remote};
use crate::progress::{Step, Ui};
use crate::state::Provision;
use crate::state::State;
use crate::up::Env;
use crate::vbox::{Output, Runner, Vbox};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

/// 가짜 VM: UUID, 상태, 포워딩 규칙(이름, 줄)
#[derive(Clone)]
pub(crate) struct FakeVm {
    pub(crate) uuid: String,
    pub(crate) state: String,
    pub(crate) rules: Vec<(String, String)>,
}

/// VBoxManage 대신 사용하는 가짜 실행기. 포트 규칙을 더하고 지우는 것과 목록 출력을 실제처럼 다룬다
#[derive(Default)]
pub(crate) struct Fake {
    pub(crate) log: RefCell<Vec<String>>,
    pub(crate) vms: RefCell<HashMap<String, FakeVm>>,
    /// VM 이름 → (스냅숏 이름, 만들 때의 상태)
    pub(crate) snapshots: RefCell<HashMap<String, Vec<(String, String)>>>,
    pub(crate) hostonlynets: RefCell<String>,
    pub(crate) hostonlyifs: RefCell<String>,
    pub(crate) bridged: RefCell<String>,
    /// VM 이름 → NIC2가 연결된 호스트 전용 네트워크. showvminfo의 `hostonly-network2`로 나온다
    pub(crate) vm_nets: RefCell<HashMap<String, String>>,
    /// NIC2를 연결한 VM의 이름(`modifyvm --nictype2`). NIC1은 모든 VM에 있다
    pub(crate) nic2: RefCell<HashSet<String>>,
    /// "VM 이름 키" → 값(`getextradata`, `setextradata`)
    pub(crate) extradata: RefCell<HashMap<String, String>>,
    /// VirtualBox의 VM 폴더. 있으면 복제가 등록하지 않은 설정 파일을 만들고 `registervm`이 읽는다
    pub(crate) machine_folder: Option<PathBuf>,
    /// 복제본의 설정 파일에 그룹이 없다(모르는 모양)
    pub(crate) odd_settings: bool,
    /// `registervm`이 그룹이 이것인 설정 파일을 받지 않는다
    pub(crate) reject_group: Option<String>,
    /// VM 이름 → 등록할 때의 그룹
    pub(crate) registered_group: RefCell<HashMap<String, String>>,
    /// VM 프로세스가 응답하지 않는 VM의 이름. `controlvm poweroff`가 끝나지 않는다
    pub(crate) hung: RefCell<Vec<String>>,
    /// `controlvm poweroff`가 앞에서부터 하나씩 이 오류로 실패한다(오류, 그 뒤 VM의 상태)
    pub(crate) poweroff_errors: RefCell<Vec<(&'static str, &'static str)>>,
    /// VM 프로세스를 끝낸 뒤의 `showvminfo`가 앞에서부터 하나씩 이렇게 된다(None은 답하지 않음, Some은 그 오류로 실패)
    pub(crate) after_kill: RefCell<Vec<Option<&'static str>>>,
    pub(crate) killed: std::cell::Cell<bool>,
    pub(crate) fail_clone: bool,
    pub(crate) fail_ipconfig: bool,
    /// 0보다 크면 showvminfo가 이만큼 "The object is not ready"로 실패한다(VM이 꺼지는 도중의 VirtualBox)
    pub(crate) not_ready: Rc<Cell<u32>>,
    /// `snapshot take`가 앞에서부터 하나씩 이 오류로 실패한다. true면 VM이 꺼질 때까지 디스크 연결을 잃는다
    pub(crate) take_errors: RefCell<Vec<(&'static str, bool)>>,
    /// `list hdds`의 출력. 비어 있지 않으면 VM의 설정 파일이 `/vms/<VM 이름>/`에 있다고 답한다
    pub(crate) hdds: RefCell<String>,
    /// 디스크 연결을 잃은 VM의 이름
    pub(crate) lost_disk: RefCell<HashSet<String>>,
}

impl Fake {
    pub(crate) fn add_vm(&self, name: &str, state: &str, rules: &[(&str, &str)]) {
        self.vms.borrow_mut().insert(
            name.into(),
            FakeVm {
                uuid: format!("uuid-{name}"),
                state: state.into(),
                rules: rules
                    .iter()
                    .map(|(n, r)| (n.to_string(), r.to_string()))
                    .collect(),
            },
        );
    }
    pub(crate) fn name_of(&self, id: &str) -> Option<String> {
        self.vms
            .borrow()
            .iter()
            .find(|(n, v)| *n == id || v.uuid == id)
            .map(|(n, _)| n.clone())
    }
    pub(crate) fn set_hidden(&self, name: &str) {
        self.extradata
            .borrow_mut()
            .insert(format!("{name} GUI/HideFromManager"), "true".into());
    }
    pub(crate) fn hidden(&self, name: &str) -> bool {
        let e = self.extradata.borrow();
        e.get(&format!("{name} GUI/HideFromManager")) == Some(&"true".to_string())
    }
    pub(crate) fn has(&self, needle: &str) -> bool {
        self.log.borrow().iter().any(|l| l.contains(needle))
    }
    pub(crate) fn rules(&self, name: &str) -> Vec<String> {
        self.vms.borrow()[name]
            .rules
            .iter()
            .map(|r| r.1.clone())
            .collect()
    }
    pub(crate) fn set_state(&self, name: &str, state: &str) {
        self.vms.borrow_mut().get_mut(name).unwrap().state = state.into();
        if !matches!(state, "running" | "paused") {
            self.lost_disk.borrow_mut().remove(name);
        }
    }
}

pub(crate) fn ok(s: &str) -> Output {
    Output {
        ok: true,
        stdout: s.into(),
        stderr: String::new(),
    }
}

pub(crate) fn fail(s: &str) -> Output {
    Output {
        ok: false,
        stdout: String::new(),
        stderr: s.into(),
    }
}

impl Fake {
    fn is_hung(&self, id: &str) -> bool {
        self.name_of(id)
            .is_some_and(|n| self.hung.borrow().contains(&n))
    }
}

impl Runner for &Fake {
    fn run_within(
        &self,
        args: &[String],
        _limit: std::time::Duration,
    ) -> Result<Option<crate::vbox::Output>, String> {
        if self.killed.get() && args[0] == "showvminfo" && !self.after_kill.borrow().is_empty() {
            let r = self.after_kill.borrow_mut().remove(0);
            self.log
                .borrow_mut()
                .push(format!("{} (after kill: {r:?})", args.join(" ")));
            return Ok(r.map(fail));
        }
        // 응답하지 않는 VM은 상태 조회도 전원 끊기도 끝나지 않는다
        if let [c, id, p] = args {
            let stuck = (c == "controlvm" && p == "poweroff") || c == "showvminfo";
            if stuck && self.is_hung(id) {
                self.log
                    .borrow_mut()
                    .push(format!("{} (no response)", args.join(" ")));
                return Ok(None);
            }
        }
        self.run(args).map(Some)
    }

    fn kill_vm_process(&self, uuid: &str) -> Result<usize, String> {
        self.log
            .borrow_mut()
            .push(format!("kill VBoxHeadless {uuid}"));
        let Some(n) = self.name_of(uuid) else {
            return Ok(0);
        };
        self.hung.borrow_mut().retain(|x| x != &n);
        self.killed.set(true);
        self.set_state(&n, "aborted");
        Ok(1)
    }

    fn run(&self, args: &[String]) -> Result<Output, String> {
        self.log.borrow_mut().push(args.join(" "));
        let a: Vec<&str> = args.iter().map(String::as_str).collect();
        Ok(match a.as_slice() {
            ["--version"] => ok("7.2.8r170730\n"),
            ["list", which @ ("vms" | "runningvms")] => ok(&self
                .vms
                .borrow()
                .iter()
                .filter(|(_, v)| *which == "vms" || v.state == "running")
                .map(|(n, v)| format!("\"{n}\" {{{}}}\n", v.uuid))
                .collect::<String>()),
            ["list", "hdds"] => ok(&self.hdds.borrow()),
            ["list", "hostonlynets"] => ok(&self.hostonlynets.borrow()),
            ["list", "hostonlyifs"] => ok(&self.hostonlyifs.borrow()),
            ["list", "bridgedifs"] => ok(&self.bridged.borrow()),
            ["showvminfo", id, ..] if self.not_ready.get() > 0 => {
                self.not_ready.set(self.not_ready.get() - 1);
                fail(&format!(
                    "VBoxManage: error: The object is not ready\nVBoxManage: error: Details: code E_ACCESSDENIED (0x80070005), component SessionMachine, interface IMachine, callee nsISupports ({id})"
                ))
            }
            ["showvminfo", id, ..] => match self.name_of(id) {
                Some(n) => {
                    let v = self.vms.borrow()[&n].clone();
                    // VM 파일에 접근하지 못하면 이름과 UUID만 나온다
                    if v.state == "inaccessible" {
                        return Ok(ok(&format!(
                            "name=\"<inaccessible>\"\nUUID=\"{}\"\n",
                            v.uuid
                        )));
                    }
                    let mut s = format!(
                        "name=\"{n}\"\nUUID=\"{}\"\nVMState=\"{}\"\n",
                        v.uuid, v.state
                    );
                    for (k, (_, r)) in v.rules.iter().enumerate() {
                        s += &format!("Forwarding({k})=\"{r}\"\n");
                    }
                    if !self.lost_disk.borrow().contains(&n) {
                        s += "\"SATA Controller-ImageUUID-0-0\"=\"disk\"\n";
                    }
                    if !self.hdds.borrow().is_empty() {
                        s += &format!("CfgFile=\"/vms/{n}/{n}.vbox\"\n");
                    }
                    s += "nic1=\"nat\"\nnictype1=\"82540EM\"\n";
                    if self.nic2.borrow().contains(&n) {
                        s += "nictype2=\"82540EM\"\n";
                    }
                    if let Some(net) = self.vm_nets.borrow().get(&n) {
                        s += &format!("nic2=\"hostonlynetwork\"\nhostonly-network2=\"{net}\"\n");
                    }
                    ok(&s)
                }
                None => fail(&format!(
                    "VBoxManage: error: Could not find a registered machine named '{id}'"
                )),
            },
            ["getextradata", id, key] => {
                let id = self.name_of(id).unwrap_or(id.to_string());
                match self.extradata.borrow().get(&format!("{id} {key}")) {
                    Some(v) => ok(&format!("Value: {v}\n")),
                    None => ok("No value set!\n"),
                }
            }
            ["setextradata", id, key] => {
                let id = self.name_of(id).unwrap_or(id.to_string());
                self.extradata.borrow_mut().remove(&format!("{id} {key}"));
                ok("")
            }
            ["setextradata", id, key, value] => {
                let id = self.name_of(id).unwrap_or(id.to_string());
                self.extradata
                    .borrow_mut()
                    .insert(format!("{id} {key}"), value.to_string());
                ok("")
            }
            ["import", _, "--vsys", "0", "--vmname", name, ..] => {
                self.add_vm(name, "poweroff", &[]);
                ok("")
            }
            ["snapshot", id, "list", ..] => {
                let n = self.name_of(id).unwrap_or(id.to_string());
                let snaps = self.snapshots.borrow().get(&n).cloned().unwrap_or_default();
                if snaps.is_empty() {
                    fail("This machine does not have any snapshots")
                } else {
                    ok(&snaps
                        .iter()
                        .enumerate()
                        .map(|(i, (s, _))| match i {
                            0 => format!("SnapshotName=\"{s}\"\n"),
                            _ => format!("SnapshotName-{i}=\"{s}\"\n"),
                        })
                        .collect::<String>())
                }
            }
            ["snapshot", id, "take" | "delete", ..]
                if self
                    .name_of(id)
                    .is_some_and(|n| self.lost_disk.borrow().contains(&n)) =>
            {
                panic!("디스크 연결을 잃은 VM의 스냅샷을 만들거나 지우면 그 상태가 굳어집니다: {args:?}")
            }
            ["snapshot", id, "take", _] if !self.take_errors.borrow().is_empty() => {
                let (error, lost) = self.take_errors.borrow_mut().remove(0);
                if lost {
                    self.lost_disk
                        .borrow_mut()
                        .insert(self.name_of(id).unwrap());
                }
                fail(error)
            }
            ["snapshot", id, "take", snap] => {
                let n = self.name_of(id).unwrap_or(id.to_string());
                let state = self
                    .vms
                    .borrow()
                    .get(&n)
                    .map(|v| v.state.clone())
                    .unwrap_or_default();
                self.snapshots
                    .borrow_mut()
                    .entry(n)
                    .or_default()
                    .push((snap.to_string(), state));
                ok("")
            }
            ["snapshot", id, "delete", snap] => {
                let n = self.name_of(id).unwrap();
                self.snapshots
                    .borrow_mut()
                    .entry(n)
                    .or_default()
                    .retain(|(s, _)| s != snap);
                ok("")
            }
            ["snapshot", id, "restore", snap] => {
                let n = self.name_of(id).unwrap();
                let st = self.vms.borrow()[&n].state.clone();
                if matches!(st.as_str(), "running" | "paused" | "gurumeditation") {
                    return Ok(fail(&format!(
                        "VBoxManage: error: Cannot delete the current state of the running machine (machine state: {st})"
                    )));
                }
                let taken = self.snapshots.borrow()[&n]
                    .iter()
                    .find(|(s, _)| s == snap)
                    .map(|(_, st)| st.clone())
                    .unwrap();
                // 실행 중에 만든 스냅숏은 저장됨 상태로 돌아온다
                let st = if taken == "running" {
                    "saved"
                } else {
                    "poweroff"
                };
                self.set_state(&n, st);
                ok("")
            }
            ["controlvm", id, "poweroff"] => {
                let n = self.name_of(id).unwrap();
                if !self.poweroff_errors.borrow().is_empty() {
                    let (error, state) = self.poweroff_errors.borrow_mut().remove(0);
                    self.set_state(&n, state);
                    return Ok(fail(error));
                }
                let st = self.vms.borrow()[&n].state.clone();
                if !matches!(st.as_str(), "running" | "paused" | "gurumeditation") {
                    return Ok(fail(&format!(
                        "VBoxManage: error: Machine '{n}' is not currently running"
                    )));
                }
                self.set_state(&n, "poweroff");
                ok("")
            }
            ["discardstate", id] => {
                let n = self.name_of(id).unwrap();
                let st = self.vms.borrow()[&n].state.clone();
                if !matches!(st.as_str(), "saved" | "aborted-saved") {
                    return Ok(fail("VBoxManage: error: Machine is not in the saved state"));
                }
                self.set_state(&n, "poweroff");
                ok("")
            }
            ["unregistervm", id, "--delete"] => {
                if let Some(n) = self.name_of(id) {
                    self.vms.borrow_mut().remove(&n);
                }
                ok("")
            }
            ["list", "systemproperties"] => ok(&match &self.machine_folder {
                Some(f) => format!("Default machine folder:          {}\n", f.display()),
                None => String::new(),
            }),
            ["clonevm", base, .., "--name", name, "--uuid", uuid, "--basefolder", folder] => {
                let dir = Path::new(folder).join(name);
                if self.fail_clone || dir.exists() {
                    return Ok(fail("VBoxManage: error: clone failed"));
                }
                // 원본의 extradata와 그룹을 물려받는다
                let key = "GUI/HideFromManager";
                let hide = match self.extradata.borrow().get(&format!("{base} {key}")) {
                    Some(v) => format!("<ExtraDataItem name=\"{key}\" value=\"{v}\"/>"),
                    None => String::new(),
                };
                let groups = match self.odd_settings {
                    true => "",
                    false => "<Groups><Group name=\"/k8slab-base\"/></Groups>",
                };
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(
                    dir.join(format!("{name}.vbox")),
                    format!("<Machine uuid=\"{{{uuid}}}\">{hide}{groups}</Machine>"),
                )
                .unwrap();
                ok("")
            }
            ["registervm", cfg] => {
                let xml = std::fs::read_to_string(cfg).unwrap();
                let name = Path::new(cfg).file_stem().unwrap().to_string_lossy();
                let after = |s: &str| {
                    let rest = xml.split(s).nth(1)?;
                    rest.split('"').next().map(str::to_string)
                };
                let group = after("<Group name=\"").unwrap_or_default();
                if self.reject_group.as_ref() == Some(&group) {
                    return Ok(fail("VBoxManage: error: invalid settings"));
                }
                self.add_vm(&name, "poweroff", &[("ssh", "ssh,tcp,,2222,,22")]);
                self.registered_group
                    .borrow_mut()
                    .insert(name.to_string(), group);
                if let Some(v) = after("HideFromManager\" value=\"") {
                    self.extradata
                        .borrow_mut()
                        .insert(format!("{name} GUI/HideFromManager"), v);
                }
                ok("")
            }
            ["clonevm", base, .., "--name", name, "--uuid", _, "--register"] => {
                if self.fail_clone {
                    return Ok(fail("VBoxManage: error: clone failed"));
                }
                let key = "GUI/HideFromManager";
                let hide = self
                    .extradata
                    .borrow()
                    .get(&format!("{base} {key}"))
                    .cloned();
                if let Some(v) = hide {
                    self.extradata
                        .borrow_mut()
                        .insert(format!("{name} {key}"), v);
                }
                // amd64 box처럼 기본 규칙 ssh(2222)가 따라온다
                self.add_vm(name, "poweroff", &[("ssh", "ssh,tcp,,2222,,22")]);
                ok("")
            }
            ["modifyvm", id, rest @ ..] if rest.contains(&"--nictype2") => {
                self.nic2.borrow_mut().insert(self.name_of(id).unwrap());
                ok("")
            }
            ["modifyvm", id, "--natpf1", "delete", rule] => {
                let n = self.name_of(id).unwrap();
                self.vms
                    .borrow_mut()
                    .get_mut(&n)
                    .unwrap()
                    .rules
                    .retain(|r| r.0 != *rule);
                ok("")
            }
            ["modifyvm", id, "--natpf1", rule] => {
                let n = self.name_of(id).unwrap();
                let mut vms = self.vms.borrow_mut();
                let v = vms.get_mut(&n).unwrap();
                let name = rule.split(',').next().unwrap().to_string();
                if v.rules.iter().any(|r| r.0 == name) {
                    return Ok(fail(
                        "VBoxManage: error: A NAT rule of this name already exists",
                    ));
                }
                v.rules.push((name, rule.to_string()));
                ok("")
            }
            ["startvm", id, ..] => {
                let n = self.name_of(id).unwrap();
                // VM에 없는 NIC의 설정이 있으면 VirtualBox가 그 장치를 만들려다 실패한다
                let nic2 = format!("{n} VBoxInternal/Devices/e1000/1/Config/LinkUpDelay");
                if self.extradata.borrow().contains_key(&nic2) && !self.nic2.borrow().contains(&n) {
                    return Ok(fail("VBoxManage: error: The VM session was aborted"));
                }
                self.set_state(&n, "running");
                ok("VM \"x\" has been successfully started.\n")
            }
            ["controlvm", id, "resume"] => {
                let n = self.name_of(id).unwrap();
                self.set_state(&n, "running");
                ok("")
            }
            ["hostonlyif", "create"] => ok(
                "Interface 'VirtualBox Host-Only Ethernet Adapter #2' was successfully created\n",
            ),
            ["hostonlyif", "ipconfig", ..] if self.fail_ipconfig => {
                fail("VBoxManage: error: access denied")
            }
            _ => ok(""),
        })
    }
}

pub(crate) const LAB: &str = r#"
[vars]
N = 2
[lab]
box = "sysnet4admin/Ubuntu-k8s"
group = "/k8s-lab"
[[node]]
name = "cp-k8s"
vm_name = "cp-k8s(lab)"
cpus = 2
memory = 2048
ip = "192.168.1.10"
ssh_port = 60010
[[node]]
count = "{N}"
name = "w{i}-k8s"
vm_name = "w{i}-k8s(lab)"
ip = "192.168.1.10{i}"
ssh_port = "6010{i}"
"#;

/// box 캐시와 실습 폴더를 임시 폴더에 만든다
pub(crate) fn setup(name: &str) -> (PathBuf, PathBuf) {
    let base = std::env::temp_dir().join(format!("k8slab-up-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let roots = base.join("boxes");
    let d = roots.join("sysnet4admin-VAGRANTSLASH-Ubuntu-k8s/1.0.0/arm64/virtualbox");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("box.ovf"), "").unwrap();
    std::fs::write(
        d.join("Vagrantfile"),
        "config.vm.base_mac = \"08002726B90E\"\n",
    )
    .unwrap();
    let labdir = base.join("lab");
    std::fs::create_dir_all(&labdir).unwrap();
    (roots, labdir)
}

pub(crate) fn env<'a>(
    fake: &'a Fake,
    roots: PathBuf,
    busy: &'static [u16],
    host_only_net: bool,
) -> (Env<&'a Fake>, Rc<RefCell<Vec<u16>>>) {
    env_with(fake, roots, busy, host_only_net, &GuestLog::default())
}

pub(crate) fn env_with<'a>(
    fake: &'a Fake,
    roots: PathBuf,
    busy: &'static [u16],
    host_only_net: bool,
    guest: &GuestLog,
) -> (Env<&'a Fake>, Rc<RefCell<Vec<u16>>>) {
    let waited = Rc::new(RefCell::new(Vec::new()));
    let w = waited.clone();
    let (g, printed) = (guest.clone(), guest.printed.clone());
    (
        Env {
            vbox: Vbox { runner: fake },
            box_roots: vec![roots],
            arch: "arm64",
            host_only_net,
            port_busy: Box::new(move |p| busy.contains(&p)),
            wait_ssh: Box::new(move |p, _, alive| {
                assert!(alive(), "SSH를 기다릴 때는 VM이 실행 중이어야 합니다");
                w.borrow_mut().push(p);
                Ok(())
            }),
            connect: Box::new(move |port| {
                Ok(Box::new(FakeRemote {
                    port,
                    log: g.clone(),
                }) as Box<dyn Remote>)
            }),
            ui: Box::new(Recorder {
                printed,
                ..Recorder::default()
            }),
            now: Box::new(|| 1700000000),
            graceful_halt: Duration::ZERO,
            confirm: Box::new(|_| Ok(true)),
            new_uuid: Box::new(|name| format!("uuid-{name}")),
            hypervisor: false,
            host_settings: Box::new(Vec::new),
            ask_continue: Box::new(|_| true),
        },
        waited,
    )
}

/// 게스트로 보낸 것(포트, 명령과 표준 입력)과 보여 준 출력
#[derive(Clone, Default)]
pub(crate) struct GuestLog {
    pub(crate) sent: Rc<RefCell<Vec<(u16, String)>>>,
    pub(crate) printed: Rc<RefCell<Vec<String>>>,
    /// 표준 입력에 이 글자가 들어 있는 명령은 종료 코드 2로 실패한다
    pub(crate) fail: Rc<RefCell<Option<&'static str>>>,
}

impl GuestLog {
    pub(crate) fn count(&self, needle: &str) -> usize {
        self.sent
            .borrow()
            .iter()
            .filter(|(_, t)| t.contains(needle))
            .count()
    }
    pub(crate) fn clear(&self) {
        self.sent.borrow_mut().clear();
    }
}

/// 화면에 보인 것을 줄로 적어 둔다. 스크립트 출력은 `    노드: 줄`, 단계는 `> 노드: 이름`(시작)과 `< 노드: 이름`(끝)이다
#[derive(Default)]
pub(crate) struct Recorder {
    pub(crate) printed: Rc<RefCell<Vec<String>>>,
    steps: RefCell<Vec<Step>>,
    current: Cell<Option<usize>>,
}

impl Recorder {
    fn push(&self, s: String) {
        self.printed.borrow_mut().push(s);
    }
    fn name(&self, i: usize) -> String {
        let s = &self.steps.borrow()[i];
        format!("{}: {}", s.node, s.label)
    }
}

impl Ui for Recorder {
    fn plan(&self, _: &Path, title: &str, steps: Vec<Step>) {
        self.push(format!("plan {title}"));
        *self.steps.borrow_mut() = steps;
    }
    fn start(&self, i: usize) {
        self.current.set(Some(i));
        self.push(format!("> {}", self.name(i)));
    }
    fn info(&self, text: &str) {
        self.push(text.to_string());
    }
    fn detail(&self, text: &str) {
        self.push(text.to_string());
    }
    fn output(&self, line: &str) {
        let node = self
            .current
            .get()
            .map(|i| self.steps.borrow()[i].node.clone())
            .unwrap_or_default();
        self.push(format!("    {node}: {line}"));
    }
    fn note(&self, text: &str) {
        self.push(text.to_string());
    }
    fn done(&self, i: usize) {
        self.push(format!("< {}", self.name(i)));
    }
    fn fail(&self) {
        self.push("fail".into());
    }
    fn finish(&self, what: &str, lines: &[String]) {
        self.push(format!("finish {what} {}", lines.join(" ")));
    }
    fn live(&self) -> bool {
        false
    }
}

pub(crate) struct FakeRemote {
    pub(crate) port: u16,
    pub(crate) log: GuestLog,
}

impl Remote for FakeRemote {
    fn exec(
        &mut self,
        command: &str,
        stdin: &[u8],
        out: &mut dyn FnMut(guest::Stream, &[u8]),
    ) -> Result<u32, String> {
        let text = format!("{command}\n{}", String::from_utf8_lossy(stdin));
        self.log.sent.borrow_mut().push((self.port, text.clone()));
        let reply = |out: &mut dyn FnMut(guest::Stream, &[u8]), s: &str| {
            out(
                guest::Stream::Out,
                format!("{}{s}", guest::MARKER).as_bytes(),
            )
        };
        if text.contains("hostname -f") {
            return Ok(1);
        }
        if let Some(k) = *self.log.fail.borrow() {
            if text.contains(k) {
                reply(out, "boom\n");
                return Ok(2);
            }
        }
        // 경로를 펼치는 요청에는 그 경로를 그대로 돌려준다
        if let Some(rest) = text.split("echo; printf ").nth(1) {
            let path = rest.lines().next().unwrap_or_default().to_string();
            reply(out, &format!("\n{path}"));
            return Ok(0);
        }
        reply(out, "ok\n");
        Ok(0)
    }
}

pub(crate) const PROV_LAB: &str = r#"
[lab]
box = "sysnet4admin/Ubuntu-k8s"
[[node]]
name = "cp"
vm_name = "cp(prov)"
hostname = "cp-k8s"
ip = "192.168.1.10"
ssh_port = 60010
provision = [
  { script = "a.sh", args = ["1.35.0"], env = { PATH = "$PATH:/usr/local/bin" } },
  { inline = "echo inline" },
  { copy = "c.txt", to = "c.txt" },
]
[[node]]
name = "w1"
vm_name = "w1(prov)"
hostname = "w1-k8s"
ip = "192.168.1.101"
ssh_port = 60101
provision = [{ script = "w.sh" }]
"#;

/// PROV_LAB과 스크립트 파일을 둔 실습 폴더
pub(crate) fn setup_prov(name: &str) -> (PathBuf, PathBuf) {
    let (roots, dir) = setup(name);
    std::fs::write(dir.join("a.sh"), "echo a\r\n").unwrap();
    std::fs::write(dir.join("w.sh"), "echo w\n").unwrap();
    std::fs::write(dir.join("c.txt"), "raw\r\n").unwrap();
    (roots, dir)
}

pub(crate) fn provision_of(dir: &Path, node: &str) -> Provision {
    State::load(dir).unwrap().nodes[node].provision
}
