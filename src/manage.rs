//! `status`, `halt`, `destroy`, `snapshot`. 설계와 근거는 `docs/commands.md`에 있다.
//! `status`의 형식은 베이그런트에서 온 것이다. 저작권 표시와 라이선스(MIT)는 `THIRD-PARTY-NOTICES.md`에 있다.

use crate::guest;
use crate::lab::{Lab, Node};
use crate::state::State;
use crate::up::{self, Env, Options};
use crate::vbox::{Runner, VmInfo, VmState};
use std::path::Path;
use std::time::{Duration, Instant};

/// 베이그런트 `status`와 같은 형식(`plugins/commands/status/command.rb`). 자동화 스크립트가 `awk '/running/{print $1}'`로 읽는다
pub fn status<R: Runner>(
    env: &Env<R>,
    dir: &Path,
    lab: &Lab,
    names: &[String],
) -> Result<String, String> {
    let nodes = up::select(lab, names)?;
    let state = State::load(dir)?;
    let width = nodes
        .iter()
        .map(|n| n.name.len())
        .max()
        .unwrap_or(0)
        .max(25);
    let mut lines = Vec::new();
    let mut last = String::new();
    for node in &nodes {
        let s = match up::existing_vm(env, &state, node)? {
            Some(i) => i.state.as_str().to_string(),
            None => "not created".to_string(),
        };
        lines.push(format!("{:width$} {s} (virtualbox)", node.name));
        last = s;
    }
    let message = if nodes.len() == 1 {
        describe(&last)
    } else {
        "These are the VMs in this folder. For details on one VM, run `k8slab status <name>`."
            .to_string()
    };
    Ok(format!(
        "Current machine states:\n\n{}\n\n{message}\n",
        lines.join("\n")
    ))
}

/// VM 1대일 때 붙이는 설명
fn describe(state: &str) -> String {
    match state {
        "not created" => "The VM has not been created yet. Run `k8slab up` to create it.",
        "running" => "The VM is running. Run `k8slab halt` to shut it down.",
        "poweroff" => "The VM is powered off. Run `k8slab up` to start it again.",
        "saved" => "The VM is in a saved state. Run `k8slab up` to resume it.",
        "paused" => "The VM is paused. Run `k8slab up` to resume it.",
        "aborted" => "The VM stopped unexpectedly. Run `k8slab up` to start it again.",
        _ => "Check the VM state in VirtualBox.",
    }
    .to_string()
}

/// 종료할 VM. `halt`, `destroy`는 적힌 순서의 반대로 한다(워커를 먼저, 컨트롤 플레인을 마지막에)
fn targets<'a, R: Runner>(
    env: &Env<R>,
    state: &State,
    lab: &'a Lab,
    names: &[String],
) -> Result<Vec<(&'a Node, Option<VmInfo>)>, String> {
    let mut out = Vec::new();
    for node in up::select(lab, names)?.into_iter().rev() {
        out.push((node, up::existing_vm(env, state, node)?));
    }
    Ok(out)
}

/// VM 1대를 종료한다(`action_halt`). 저장된 상태는 버리고 일시 정지는 푼다. 실행 중이면 SSH로 `systemctl poweroff`를 보내고
/// `graceful_halt`만큼 기다린 뒤에도 켜져 있으면 전원을 끊는다. `force`이거나 SSH로 접속하지 못하면 바로 끊는다(베이그런트
/// GracefulHalt는 게스트가 준비되지 않으면 기다리지 않는다). 전원을 끊는 것은 실행 중과 gurumeditation일 때뿐이다
/// (ForcedHalt). 그 밖의 상태(꺼짐, aborted, aborted-saved 등)는 그대로 둔다
fn halt_vm<R: Runner>(env: &Env<R>, node: &Node, info: &VmInfo, force: bool) -> Result<(), String> {
    match info.state.as_str() {
        "saved" => {
            println!("==> {}: Discarding saved state", node.name);
            return env.vbox.discard_state(&info.uuid);
        }
        "paused" => env.vbox.resume(&info.uuid)?,
        "running" => {}
        "gurumeditation" => {
            println!("==> {}: Powering off (gurumeditation)", node.name);
            return env.vbox.poweroff(&info.uuid);
        }
        _ => return Ok(()),
    }
    if !force && graceful(env, node, info)? {
        return Ok(());
    }
    println!("==> {}: Powering off", node.name);
    if !force {
        return env.vbox.poweroff(&info.uuid);
    }
    // `halt -f`와 `destroy`: VM 프로세스가 응답하지 않으면 전원 끊기가 끝나지 않으므로 그 프로세스를 직접 끝낸다
    if env.vbox.poweroff_or_kill(&info.uuid, FORCE_WAIT)? {
        println!(
            "==> {}: VM process did not respond for {}s, ended it",
            node.name,
            FORCE_WAIT.as_secs()
        );
    }
    Ok(())
}

/// `halt -f`와 `destroy`가 VM을 조회하기 전에 부른다. VM 프로세스가 응답하지 않으면 상태 조회부터 끝나지 않으므로, 대상
/// VM마다 응답하는지 먼저 보고 응답하지 않는 프로세스를 끝낸다
fn end_hung_vms<R: Runner>(
    env: &Env<R>,
    state: &State,
    lab: &Lab,
    names: &[String],
) -> Result<(), String> {
    for node in up::select(lab, names)? {
        let Some(uuid) = state
            .nodes
            .get(&node.name)
            .map(|n| n.uuid.as_str())
            .filter(|u| !u.is_empty())
        else {
            continue;
        };
        if env.vbox.end_if_hung(uuid, FORCE_WAIT)? {
            println!(
                "==> {}: VM process did not respond for {}s, ended it",
                node.name,
                FORCE_WAIT.as_secs()
            );
        }
    }
    Ok(())
}

/// 강제로 전원을 끊을 때 VBoxManage를 기다리는 시간. 보통 몇 초면 끝난다. 넘으면 VM 프로세스가 응답하지 않는 것으로 본다
const FORCE_WAIT: Duration = Duration::from_secs(60);

/// 정상 종료를 기다리는 시간(베이그런트 `graceful_halt_timeout`의 기본값). 게스트가 컨테이너를 기다리는 시간
/// ([`guest::STOP_WAIT`])보다 넉넉히 길어야 한다
pub const GRACEFUL_HALT: Duration = Duration::from_secs(60);

/// 정상 종료를 보내고 꺼지기를 기다린다. 꺼졌으면 true
fn graceful<R: Runner>(env: &Env<R>, node: &Node, info: &VmInfo) -> Result<bool, String> {
    println!("==> {}: Attempting graceful shutdown", node.name);
    let Some(port) = up::ssh_port_of(info) else {
        return Ok(false);
    };
    let Ok(mut r) = (env.connect)(port) else {
        println!("==> {}: Could not connect over SSH, not waiting", node.name);
        return Ok(false);
    };
    guest::power_off(&mut *r);
    let start = Instant::now();
    loop {
        // VM이 꺼지는 도중에는 showvminfo가 잠깐 실패한다("The object is not ready", E_ACCESSDENIED). 기다리는 동안은
        // 다시 묻는다(베이그런트 read_state도 retryable로 다시 묻는다)
        match env.vbox.info(&info.uuid) {
            Ok(Some(i)) if i.state == VmState::PowerOff => return Ok(true),
            Err(e) if start.elapsed() >= env.graceful_halt => return Err(e),
            _ => {}
        }
        if start.elapsed() >= env.graceful_halt {
            return Ok(false);
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// VirtualBox가 VM 파일에 접근하지 못하는 VM은 건드리지 않고 알린다
fn inaccessible(node: &Node, info: &VmInfo) -> bool {
    if info.state.as_str() != "inaccessible" {
        return false;
    }
    eprintln!(
        "{}: VirtualBox cannot access the VM files (inaccessible). Check the VM in VirtualBox. Skipping this VM.",
        node.name
    );
    true
}

pub fn halt<R: Runner>(
    env: &Env<R>,
    dir: &Path,
    lab: &Lab,
    names: &[String],
    force: bool,
) -> Result<(), String> {
    let state = State::load(dir)?;
    if force {
        end_hung_vms(env, &state, lab, names)?;
    }
    for (node, info) in targets(env, &state, lab, names)? {
        match info {
            Some(i) if inaccessible(node, &i) => {}
            Some(i) => halt_vm(env, node, &i, force)?,
            None => println!("==> {}: VM not found (not created)", node.name),
        }
    }
    Ok(())
}

/// `destroy`에서 묻고 지우지 않은 VM 수와 물은 VM 수. 베이그런트는 모두 거절하면 1, 일부만 거절하면 2로 끝난다
/// (`plugins/commands/destroy/command.rb`)
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Declined {
    pub declined: usize,
    pub asked: usize,
}

/// VM을 지운다(`action_destroy`). `force`가 아니면 VM마다 묻는다. 실행 중이면 바로 전원을 끊는다(베이그런트 기본값)
pub fn destroy<R: Runner>(
    env: &Env<R>,
    dir: &Path,
    lab: &Lab,
    names: &[String],
    force: bool,
) -> Result<Declined, String> {
    let mut answer = Declined::default();
    let mut state = State::load(dir)?;
    if force {
        end_hung_vms(env, &state, lab, names)?;
    }
    let vms = targets(env, &state, lab, names)?;
    // 묻지 않을 때는 모두 끈 뒤에 지운다. VM을 하나 지우면 VirtualBox 관리자 창의 선택이 다음 VM으로 옮겨 가 그 VM의 정보를 읽는데,
    // 그때 그 VM을 끄고 지우면 관리자 창에 "세션을 열 수 없습니다" 오류가 뜰 수 있다
    if force {
        for (node, info) in &vms {
            if let Some(info) = info {
                if info.state.as_str() != "inaccessible" {
                    halt_vm(env, node, info, true)?;
                }
            }
        }
    }
    for (node, info) in vms {
        let Some(info) = info else {
            println!("==> {}: VM not found (not created)", node.name);
            if state.nodes.remove(&node.name).is_some() {
                state.save(dir)?;
            }
            continue;
        };
        if inaccessible(node, &info) {
            continue;
        }
        if !force {
            answer.asked += 1;
            if !(env.confirm)(&format!("{}: Delete this VM? [y/N] ", node.name))? {
                answer.declined += 1;
                println!("==> {}: Not deleting the VM", node.name);
                continue;
            }
        }
        if !force {
            halt_vm(env, node, &info, true)?;
        }
        println!("==> {}: Deleting the VM and its disks", node.name);
        env.vbox.delete(&info.uuid)?;
        state.nodes.remove(&node.name);
        state.save(dir)?;
    }
    Ok(answer)
}

/// `snapshot save [VM] <이름>`, `restore [VM] <이름>`의 인자를 나눈다
fn split_args(args: &[String]) -> Result<(Vec<String>, String), String> {
    match args {
        [name] => Ok((Vec::new(), name.clone())),
        [vm, name] => Ok((vec![vm.clone()], name.clone())),
        _ => Err("Usage: k8slab snapshot <save|restore> [VM] <snapshot name>".into()),
    }
}

/// `snapshot save`(`plugins/commands/snapshot/command/save.rb`). 같은 이름이 있으면 `force`일 때 지우고 다시 만들고
/// 아니면 멈춘다.
///
/// VirtualBox는 실행 중인 VM의 스냅샷을 만들 때 VM을 멈추기 전에 새 디스크부터 만든다. 그때 VM이 사용 중인 디스크 파일을 열어 검사하므로
/// VM이 기록하는 순간과 겹치면 드물게 실패한다(`VERR_VD_VMDK_INVALID_HEADER`). 그래서 실행 중인 VM은 저장하기 직전에 기록할 것을 먼저 모두
/// 기록하게 해서 겹칠 확률을 줄인다. 그래도 실패하면 다시 하지 않는다([`needs_halt`])
pub fn snapshot_save<R: Runner>(
    env: &Env<R>,
    dir: &Path,
    lab: &Lab,
    args: &[String],
    force: bool,
) -> Result<(), String> {
    let (names, snap) = split_args(args)?;
    let state = State::load(dir)?;
    // 저장할 수 없는 VM이 있으면 다른 VM의 스냅샷을 만들거나 지우기 전에 멈춘다
    let mut vms = Vec::new();
    for node in up::select(lab, &names)? {
        let Some(info) = up::existing_vm(env, &state, node)? else {
            println!("==> {}: VM not found (not created), skipping", node.name);
            continue;
        };
        up::check_disk(node, &info)?;
        if matches!(info.state, VmState::Running | VmState::Paused) && info.disks.is_empty() {
            return Err(needs_halt(
                node,
                &snap,
                "An earlier snapshot of this VM failed, and VirtualBox cannot save it until it is halted.",
            ));
        }
        let exists = env.vbox.has_snapshot(&info.uuid, &snap)?;
        if exists && !force {
            return Err(format!(
                "{}: Snapshot {snap} already exists. Add `--force` to replace it.",
                node.name
            ));
        }
        vms.push((node, info, exists));
    }
    // 적힌 순서의 반대로 저장해 컨트롤 플레인을 마지막에 저장한다. VM을 1대씩 저장하므로 저장한 때가 서로 다르다. 컨트롤 플레인을 먼저
    // 저장하면 그 뒤에 워커가 API 서버에 기록한 것이 되돌린 컨트롤 플레인에 없고, 워커는 기록했다고 알고 있어 다시 보내지 않는다
    for (node, info, exists) in vms.into_iter().rev() {
        if exists {
            println!("==> {}: Deleting snapshot {snap}", node.name);
            env.vbox.delete_snapshot(&info.uuid, &snap)?;
        }
        println!("==> {}: Saving snapshot {snap}", node.name);
        if info.state == VmState::Running {
            if let Some(Ok(mut r)) = up::ssh_port_of(&info).map(|p| (env.connect)(p)) {
                guest::flush_disk(&mut *r);
            }
        }
        if let Err(e) = env.vbox.take_snapshot(&info.uuid, &snap) {
            let lost = matches!(env.vbox.info(&info.uuid), Ok(Some(i)) if i.disks.is_empty());
            return Err(match lost {
                true => {
                    let why = "The VM still runs and its data is intact, but VirtualBox cannot save it again until it is halted.";
                    format!("{e}\n{}", needs_halt(node, &snap, why))
                }
                false => e,
            });
        }
    }
    Ok(())
}

/// 실행 중에 저장하다 실패한 VM을 어떻게 저장할지 알린다.
///
/// VirtualBox(7.2.24까지 확인)는 새 디스크를 만들지 못하면 그 VM의 디스크 연결을 잃는다. 연결 목록을 비운 뒤에 새 디스크를 만들고
/// (`Machine::i_createImplicitDiffs`), 되돌릴 때는 새로 만든 디스크가 없으면 바로 끝난다(`i_deleteImplicitDiffs`). VM은 그대로 돌고
/// 전원을 끄면 연결이 돌아온다. 끄기 전에 다시 저장하면 성공했다고 나오지만 디스크가 없어 되돌릴 수 없는 스냅샷이 되고, 연결을 잃은 상태가
/// 굳어진다
fn needs_halt(node: &Node, snap: &str, why: &str) -> String {
    let n = &node.name;
    format!(
        "{n}: {why} Run `k8slab halt {n}`, then `k8slab snapshot save {n} {snap}` and `k8slab up {n}`."
    )
}

/// `snapshot restore`(`action_snapshot_restore`). 전원을 끊고 복원한 뒤 `start`이면 `up`과 같이 시작한다. 실행 중에 만든
/// 스냅숏은 저장됨 상태로 돌아오므로 다시 시작만 한다
pub fn snapshot_restore<R: Runner>(
    env: &Env<R>,
    dir: &Path,
    lab: &Lab,
    args: &[String],
    no_provision: bool,
    start: bool,
) -> Result<(), String> {
    let (names, snap) = split_args(args)?;
    let state = State::load(dir)?;
    // 되돌릴 수 없는 VM이 있으면 다른 VM을 종료하기 전에 멈춘다. 이름을 주지 않았으면 아직 만들지 않은 VM은 건너뛴다
    let mut vms = Vec::new();
    for node in up::select(lab, &names)? {
        let Some(info) = up::existing_vm(env, &state, node)? else {
            if names.is_empty() {
                println!("==> {}: VM not found (not created), skipping", node.name);
                continue;
            }
            return Err(format!(
                "{}: VM not found (not created). Run `k8slab up` first.",
                node.name
            ));
        };
        if !env.vbox.has_snapshot(&info.uuid, &snap)? {
            return Err(format!(
                "{}: Snapshot {snap} not found. No VM was changed.",
                node.name
            ));
        }
        vms.push((node, info));
    }
    if vms.is_empty() {
        return Err("No VMs to restore. Run `k8slab up` first.".into());
    }
    let mut restored = Vec::new();
    for (node, info) in vms {
        // 베이그런트처럼 바로 종료한다(action_halt, force_halt). 저장된 상태는 버리고 gurumeditation도 전원을 끊는다
        halt_vm(env, node, &info, true)?;
        println!("==> {}: Restoring snapshot {snap}", node.name);
        env.vbox.restore_snapshot(&info.uuid, &snap)?;
        restored.push(node.name.clone());
    }
    // 모두 되돌린 뒤 `up` 1번으로 시작한다. 노드마다 `up`을 부르면 Windows 하이퍼바이저 확인을 노드마다 묻는다
    if start {
        up::up(
            env,
            dir,
            lab,
            &Options {
                names: restored,
                no_provision,
            },
        )?;
    }
    Ok(())
}

/// `snapshot list`(`plugins/commands/snapshot/command/list.rb`)
pub fn snapshot_list<R: Runner>(
    env: &Env<R>,
    dir: &Path,
    lab: &Lab,
    names: &[String],
) -> Result<String, String> {
    let state = State::load(dir)?;
    let mut out = String::new();
    for node in up::select(lab, names)? {
        let Some(info) = up::existing_vm(env, &state, node)? else {
            out += &format!("==> {}: VM not found (not created)\n", node.name);
            continue;
        };
        let snaps = env.vbox.snapshots(&info.uuid)?;
        if snaps.is_empty() {
            out += &format!("==> {}: No snapshots\n", node.name);
            continue;
        }
        out += &format!("==> {}:\n", node.name);
        for s in snaps {
            out += &s;
            out.push('\n');
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lab;
    use crate::testutil::*;

    /// LAB(cp-k8s, w1-k8s, w2-k8s)을 올린 상태
    fn running(name: &str) -> (Fake, PathBuf, PathBuf, Lab) {
        let (roots, dir) = setup(name);
        let fake = Fake::default();
        let lab = lab::parse(LAB).unwrap();
        {
            let (e, _) = env(&fake, roots.clone(), &[], true);
            up::up(&e, &dir, &lab, &Options::default()).unwrap();
        }
        (fake, roots, dir, lab)
    }

    use std::path::PathBuf;

    /// 자동화 스크립트의 `awk '/running/{print $1}'`
    fn awk_running(out: &str) -> Vec<String> {
        out.lines()
            .filter(|l| l.contains("running"))
            .map(|l| l.split_whitespace().next().unwrap().to_string())
            .collect()
    }

    #[test]
    fn status_reads_like_vagrant() {
        let (fake, roots, dir, lab) = running("status");
        fake.set_state("w1-k8s(lab)", "poweroff");
        let (e, _) = env(&fake, roots, &[], true);
        let out = status(&e, &dir, &lab, &[]).unwrap();
        assert!(out.starts_with(
            "Current machine states:\n\ncp-k8s                    running (virtualbox)\n"
        ));
        assert!(out.contains("w1-k8s                    poweroff (virtualbox)\n"));
        assert_eq!(awk_running(&out), ["cp-k8s", "w2-k8s"]);

        let (_, empty) = setup("status-empty");
        let out = status(&e, &empty, &lab, &["cp-k8s".into()]).unwrap();
        assert!(out.contains(
            "cp-k8s                    not created (virtualbox)\n\nThe VM has not been created yet"
        ));
        assert!(awk_running(&out).is_empty());
    }

    #[test]
    fn halt_goes_in_reverse_and_tries_a_clean_shutdown_first() {
        let (fake, roots, dir, lab) = running("halt");
        let log = GuestLog::default();
        let (e, _) = env_with(&fake, roots.clone(), &[], true, &log);
        fake.set_state("w2-k8s(lab)", "saved");
        fake.log.borrow_mut().clear();
        halt(&e, &dir, &lab, &[], false).unwrap();
        let l = fake.log.borrow().clone();
        let pos = |s: &str| {
            l.iter()
                .position(|x| x == s)
                .unwrap_or_else(|| panic!("{s}: {l:?}"))
        };
        // 워커부터. 저장된 VM은 상태를 버리고 실행 중인 VM은 정상 종료를 보낸 뒤(시험에서는 기다리지 않는다) 전원을 끊는다
        assert!(pos("discardstate uuid-w2-k8s(lab)") < pos("controlvm uuid-w1-k8s(lab) poweroff"));
        assert!(
            pos("controlvm uuid-w1-k8s(lab) poweroff") < pos("controlvm uuid-cp-k8s(lab) poweroff")
        );
        assert_eq!(log.count("systemctl poweroff"), 2);

        // 꺼진 VM은 그대로 두고 -f는 정상 종료를 시도하지 않는다
        fake.set_state("cp-k8s(lab)", "running");
        fake.log.borrow_mut().clear();
        log.clear();
        halt(&e, &dir, &lab, &[], true).unwrap();
        assert_eq!(
            fake.log
                .borrow()
                .iter()
                .filter(|x| x.contains("poweroff"))
                .count(),
            1
        );
        assert_eq!(log.count("systemctl poweroff"), 0);
    }

    #[test]
    fn powering_off_a_vm_that_just_went_off_is_not_an_error() {
        let (fake, roots, _dir, _lab) = running("justoff");
        let (e, _) = env(&fake, roots, &[], true);
        // 정상 종료가 끝난 직후: VirtualBox는 "is not currently running"으로 실패한다
        fake.set_state("cp-k8s(lab)", "poweroff");
        assert_eq!(e.vbox.poweroff("uuid-cp-k8s(lab)"), Ok(()));
        assert_eq!(
            e.vbox
                .poweroff_or_kill("uuid-cp-k8s(lab)", Duration::from_secs(1)),
            Ok(false)
        );
    }

    #[test]
    fn forced_halt_and_destroy_end_a_vm_process_that_does_not_respond() {
        let (fake, roots, dir, lab) = running("hung");
        let (e, _) = env(&fake, roots, &[], true);
        fake.hung.borrow_mut().push("w1-k8s(lab)".into());
        halt(&e, &dir, &lab, &["w1-k8s".to_string()], true).unwrap();
        // 응답하지 않는 VM은 상태 조회부터 끝나지 않는다. 조회를 기다리다 그 프로세스를 끝낸다
        assert!(fake.has("showvminfo uuid-w1-k8s(lab) --machinereadable (no response)"));
        assert!(fake.has("kill VBoxHeadless uuid-w1-k8s(lab)"));
        // -f가 아니면 프로세스를 끝내지 않는다(이 시험에서는 가짜 실행기가 조회를 기다리지 않는다)
        assert_eq!(fake.vms.borrow()["w1-k8s(lab)"].state, "aborted");
        // 응답하는 VM의 프로세스는 건드리지 않는다
        halt(&e, &dir, &lab, &["cp-k8s".to_string()], true).unwrap();
        assert!(!fake.has("kill VBoxHeadless uuid-cp-k8s(lab)"));
        // destroy도 응답하지 않는 VM을 끝낸 뒤 지운다
        fake.set_state("w1-k8s(lab)", "running");
        fake.hung.borrow_mut().push("w1-k8s(lab)".into());
        fake.log.borrow_mut().clear();
        destroy(&e, &dir, &lab, &["w1-k8s".to_string()], true).unwrap();
        let log = fake.log.borrow();
        let pos = |s: &str| log.iter().position(|x| x.contains(s)).unwrap();
        assert!(
            pos("kill VBoxHeadless uuid-w1-k8s(lab)")
                < pos("unregistervm uuid-w1-k8s(lab) --delete")
        );
    }

    #[test]
    fn waits_for_virtualbox_after_ending_a_vm_process() {
        let unavailable = "VBoxManage.exe: error: Failed to get a console object from the direct session (RPC_S_SERVER_UNAVAILABLE/0x800706ba)";
        let (fake, roots, dir, lab) = running("after-kill");
        let (e, _) = env(&fake, roots, &[], true);
        let hang = || fake.hung.borrow_mut().push("w1-k8s(lab)".into());
        let w1 = ["w1-k8s".to_string()];
        // 끝낸 직후의 조회가 답하지 않거나 실패해도 다시 묻고 계속한다
        hang();
        fake.after_kill
            .borrow_mut()
            .extend([None, Some(unavailable)]);
        halt(&e, &dir, &lab, &w1, true).unwrap();
        assert!(fake.after_kill.borrow().is_empty());
        // VirtualBox가 끝까지 답하지 않으면 끝없이 기다리지 않고 알린다. VM은 지우지 않는다
        fake.set_state("w1-k8s(lab)", "running");
        fake.killed.set(false);
        hang();
        fake.after_kill.borrow_mut().extend([None; 12]);
        let err = destroy(&e, &dir, &lab, &w1, true).unwrap_err();
        assert!(err.contains("VirtualBox does not respond"), "{err}");
        assert!(!fake
            .log
            .borrow()
            .iter()
            .any(|x| x.starts_with("unregistervm")));
    }

    #[test]
    fn a_vm_that_dies_while_powering_off_is_still_deleted() {
        let died = "VBoxManage: error: Failed to power off machine.\nVBoxManage: error: The VM session was aborted";
        let locked = "VBoxManage: error: The machine is already locked by a session (or being locked or unlocked)";
        let (fake, roots, dir, lab) = running("dies");
        let (e, _) = env(&fake, roots, &[], true);
        // 끄는 도중 VM 프로세스가 죽음(aborted), 다른 프로세스가 잠시 잡고 있음(그대로 실행 중)
        fake.poweroff_errors
            .borrow_mut()
            .extend([(died, "aborted"), (locked, "running")]);
        destroy(&e, &dir, &lab, &[], true).unwrap();
        assert!(fake.poweroff_errors.borrow().is_empty());
        assert!(fake.vms.borrow().keys().all(|k| !k.ends_with("(lab)")));
        assert!(State::load(&dir).unwrap().nodes.is_empty());
    }

    #[test]
    fn a_vm_that_stays_on_after_a_failed_poweroff_is_an_error() {
        let (fake, roots, dir, lab) = running("stays-on");
        let (e, _) = env(&fake, roots, &[], true);
        fake.poweroff_errors
            .borrow_mut()
            .push(("VBoxManage: error: Something else", "running"));
        let err = destroy(&e, &dir, &lab, &[], true).unwrap_err();
        assert!(err.contains("Something else"), "{err}");
        // 끄지 못한 VM이 있으면 아무것도 지우지 않는다
        assert!(!fake
            .log
            .borrow()
            .iter()
            .any(|x| x.starts_with("unregistervm")));
    }

    #[test]
    fn forced_destroy_powers_off_all_vms_before_deleting_any() {
        let (fake, roots, dir, lab) = running("destroy-order");
        let (e, _) = env(&fake, roots, &[], true);
        fake.log.borrow_mut().clear();
        destroy(&e, &dir, &lab, &[], true).unwrap();
        let l = fake.log.borrow();
        let last_off = l.iter().rposition(|x| x.ends_with(" poweroff")).unwrap();
        let first_delete = l
            .iter()
            .position(|x| x.starts_with("unregistervm"))
            .unwrap();
        assert!(last_off < first_delete, "{l:?}");
        assert_eq!(l.iter().filter(|x| x.ends_with(" poweroff")).count(), 3);
    }

    #[test]
    fn destroy_asks_unless_forced_and_forgets_the_vm() {
        let (fake, roots, dir, lab) = running("destroy");
        let (mut e, _) = env(&fake, roots, &[], true);
        e.confirm = Box::new(|q| Ok(!q.starts_with("w1-k8s")));
        destroy(&e, &dir, &lab, &[], false).unwrap();
        assert!(fake.vms.borrow().contains_key("w1-k8s(lab)"));
        assert!(
            !fake.vms.borrow().contains_key("cp-k8s(lab)")
                && !fake.vms.borrow().contains_key("w2-k8s(lab)")
        );
        let s = State::load(&dir).unwrap();
        assert_eq!(s.nodes.keys().collect::<Vec<_>>(), ["w1-k8s"]);
        let l = fake.log.borrow().clone();
        let pos = |s: &str| l.iter().position(|x| x == s).unwrap();
        assert!(
            pos("unregistervm uuid-w2-k8s(lab) --delete")
                < pos("unregistervm uuid-cp-k8s(lab) --delete")
        );

        e.confirm = Box::new(|_| panic!("-f이면 묻지 않습니다"));
        destroy(&e, &dir, &lab, &[], true).unwrap();
        // 기본 VM은 남는다
        assert_eq!(
            fake.vms.borrow().keys().collect::<Vec<_>>(),
            ["Ubuntu-k8s-1.0.0-arm64-base(k8slab)"]
        );
        assert!(State::load(&dir).unwrap().nodes.is_empty());
        // 다시 up하면 새로 만든다
        up::up(&e, &dir, &lab, &Options::default()).unwrap();
        assert_eq!(fake.vms.borrow().len(), 4);
    }

    #[test]
    fn snapshot_restore_asks_about_windows_hypervisor_once() {
        let (fake, roots, dir, lab) = running("snap-hyperv");
        let (mut e, _) = env(&fake, roots, &[], true);
        snapshot_save(&e, &dir, &lab, &["s".to_string()], false).unwrap();
        e.hypervisor = true;
        let asked = std::rc::Rc::new(std::cell::Cell::new(0));
        let a = asked.clone();
        e.ask_continue = Box::new(move |_| {
            a.set(a.get() + 1);
            true
        });
        snapshot_restore(&e, &dir, &lab, &["s".to_string()], true, true).unwrap();
        assert_eq!(asked.get(), 1);
    }

    #[test]
    fn failed_live_snapshot_waits_for_a_halt() {
        let (fake, roots, dir, lab) = running("snaplost");
        let guest = GuestLog::default();
        let (e, _) = env_with(&fake, roots, &[], true, &guest);
        let save = |args: &[&str], force| {
            let a: Vec<String> = args.iter().map(|s| s.to_string()).collect();
            snapshot_save(&e, &dir, &lab, &a, force)
        };
        let count = |s: &str| fake.log.borrow().iter().filter(|l| l.contains(s)).count();
        // 실행 중인 VM은 저장하기 전에 기록할 것을 먼저 기록하게 한다
        save(&["good"], false).unwrap();
        assert_eq!(guest.count("sync"), 3);
        // 실패하면 다시 하지 않고 끈 뒤에 저장하라고 안내한다
        let busy =
            "VBoxManage: error: VMDK: inconsistency between grain table and backup grain table in \
                    '/vms/w1/x.vmdk' (VERR_VD_VMDK_INVALID_HEADER)";
        *fake.take_errors.borrow_mut() = vec![(busy, true)];
        fake.log.borrow_mut().clear();
        let err = save(&["w1-k8s", "s"], false).unwrap_err();
        assert!(err.contains("VERR_VD_VMDK_INVALID_HEADER"), "{err}");
        assert!(
            err.contains(
                "Run `k8slab halt w1-k8s`, then `k8slab snapshot save w1-k8s s` and `k8slab up w1-k8s`."
            ),
            "{err}"
        );
        assert_eq!(count(" take "), 1);
        // 끄기 전에는 앞 노드의 스냅샷도 지우거나 만들지 않는다
        fake.log.borrow_mut().clear();
        let err = save(&["good"], true).unwrap_err();
        assert!(err.starts_with("w1-k8s: An earlier snapshot"), "{err}");
        assert_eq!((count(" take "), count(" delete ")), (0, 0));
        // 끄면 연결이 돌아온다. 꺼진 VM은 기록할 것이 없다
        halt(&e, &dir, &lab, &["w1-k8s".into()], true).unwrap();
        guest.clear();
        save(&["w1-k8s", "s"], false).unwrap();
        assert_eq!(guest.count("sync"), 0);
        // 디스크 연결이 그대로인 실패에는 안내를 붙이지 않는다
        *fake.take_errors.borrow_mut() = vec![("VBoxManage: error: VERR_DISK_FULL", false)];
        let err = save(&["cp-k8s", "t"], false).unwrap_err();
        assert!(
            err.contains("VERR_DISK_FULL") && !err.contains("k8slab halt"),
            "{err}"
        );
        // 끄지 않고 다시 저장한 VM은 꺼도 연결이 돌아오지 않는다. 저장하지도 시작하지도 않고 바로 알린다
        fake.lost_disk.borrow_mut().insert("w1-k8s(lab)".into());
        fake.log.borrow_mut().clear();
        let err = save(&["w1-k8s", "u"], false).unwrap_err();
        assert!(err.starts_with("w1-k8s: This VM has no disk"), "{err}");
        assert_eq!(
            up::up(&e, &dir, &lab, &Options::default()).unwrap_err(),
            err
        );
        assert_eq!((count(" take "), count("startvm")), (0, 0));
    }

    #[test]
    fn snapshot_save_list_restore_like_vagrant() {
        let (fake, roots, dir, lab) = running("snap");
        let (e, waited) = env(&fake, roots, &[], true);
        let save = |args: &[&str], force| {
            let a: Vec<String> = args.iter().map(|s| s.to_string()).collect();
            snapshot_save(&e, &dir, &lab, &a, force)
        };
        save(&["base-no-cni"], false).unwrap();
        // 컨트롤 플레인을 마지막에 저장한다
        let taken: Vec<String> = fake
            .log
            .borrow()
            .iter()
            .filter(|l| l.ends_with(" take base-no-cni"))
            .map(|l| l.split_whitespace().nth(1).unwrap().to_string())
            .collect();
        assert_eq!(
            taken,
            ["uuid-w2-k8s(lab)", "uuid-w1-k8s(lab)", "uuid-cp-k8s(lab)"]
        );
        let out = snapshot_list(&e, &dir, &lab, &[]).unwrap();
        assert!(
            out.contains("==> cp-k8s:\nbase-no-cni\n==> w1-k8s:\nbase-no-cni\n"),
            "{out}"
        );
        // 같은 이름은 --force일 때만 바꾼다
        assert!(save(&["base-no-cni"], false)
            .unwrap_err()
            .contains("--force"));
        save(&["cp-k8s", "base-no-cni"], true).unwrap();
        assert!(fake.has("snapshot uuid-cp-k8s(lab) delete base-no-cni"));

        // 되돌리면 저장됨 상태로 돌아와 다시 시작만 한다
        fake.log.borrow_mut().clear();
        waited.borrow_mut().clear();
        let a = vec!["base-no-cni".to_string()];
        snapshot_restore(&e, &dir, &lab, &a, true, true).unwrap();
        assert!(fake.has("controlvm uuid-cp-k8s(lab) poweroff"));
        assert!(fake.has("snapshot uuid-cp-k8s(lab) restore base-no-cni"));
        assert!(fake.has("startvm uuid-cp-k8s(lab)") && !fake.has("modifyvm uuid-cp-k8s(lab)"));
        assert_eq!(*waited.borrow(), vec![60010, 60101, 60102]);

        // --no-start
        fake.log.borrow_mut().clear();
        let a = vec!["w1-k8s".to_string(), "base-no-cni".to_string()];
        snapshot_restore(&e, &dir, &lab, &a, true, false).unwrap();
        assert!(!fake.has("startvm"));
        assert_eq!(fake.vms.borrow()["w1-k8s(lab)"].state, "saved");

        let a = vec!["none".to_string()];
        assert!(snapshot_restore(&e, &dir, &lab, &a, true, true)
            .unwrap_err()
            .contains("none"));
        let out = snapshot_list(&e, &dir, &lab, &["w2-k8s".into()]).unwrap();
        assert_eq!(out, "==> w2-k8s:\nbase-no-cni\n");
    }

    #[test]
    fn restore_checks_every_vm_before_changing_any() {
        let (fake, roots, dir, lab) = running("restore-check");
        let (e, _) = env(&fake, roots, &[], true);
        let s = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // w2만 스냅샷이 없다
        snapshot_save(&e, &dir, &lab, &s(&["cp-k8s", "base"]), false).unwrap();
        snapshot_save(&e, &dir, &lab, &s(&["w1-k8s", "base"]), false).unwrap();
        fake.log.borrow_mut().clear();
        let err = snapshot_restore(&e, &dir, &lab, &s(&["base"]), true, true).unwrap_err();
        assert!(err.contains("w2-k8s") && err.contains("base"), "{err}");
        assert!(!fake.has("poweroff") && !fake.has(" restore ") && !fake.has("startvm"));

        // 아직 만들지 않은 VM은 건너뛰고 나머지를 되돌린다. 이름을 준 VM이 없으면 멈춘다
        destroy(&e, &dir, &lab, &s(&["w2-k8s"]), true).unwrap();
        fake.log.borrow_mut().clear();
        snapshot_restore(&e, &dir, &lab, &s(&["base"]), true, true).unwrap();
        assert!(fake.has("snapshot uuid-cp-k8s(lab) restore base"));
        assert!(fake.has("snapshot uuid-w1-k8s(lab) restore base"));
        assert!(!fake.has("clonevm"), "없던 VM을 만들지 않는다");
        let err = snapshot_restore(&e, &dir, &lab, &s(&["w2-k8s", "base"]), true, true);
        assert!(err.unwrap_err().contains("w2-k8s: VM not found"));

        destroy(&e, &dir, &lab, &[], true).unwrap();
        let err = snapshot_restore(&e, &dir, &lab, &s(&["base"]), true, true).unwrap_err();
        assert!(err.contains("k8slab up"), "{err}");
    }

    #[test]
    fn odd_vm_states_do_not_stop_the_other_vms() {
        let (fake, roots, dir, lab) = running("odd");
        fake.set_state("cp-k8s(lab)", "gurumeditation");
        fake.set_state("w1-k8s(lab)", "aborted-saved");
        fake.set_state("w2-k8s(lab)", "inaccessible");
        let log = GuestLog::default();
        let (e, _) = env_with(&fake, roots, &[], true, &log);
        let out = status(&e, &dir, &lab, &[]).unwrap();
        assert!(
            out.contains("cp-k8s                    gurumeditation (virtualbox)"),
            "{out}"
        );
        assert!(
            out.contains("w1-k8s                    aborted-saved (virtualbox)"),
            "{out}"
        );
        assert!(
            out.contains("w2-k8s                    inaccessible (virtualbox)"),
            "{out}"
        );

        // gurumeditation은 정상 종료를 시도하지 않고 전원을 끊는다. aborted-saved는 그대로 두고 inaccessible은 건너뛴다
        halt(&e, &dir, &lab, &[], false).unwrap();
        assert!(fake.has("controlvm uuid-cp-k8s(lab) poweroff"));
        assert_eq!(log.count("systemctl poweroff"), 0);
        assert!(!fake.has("discardstate"));

        fake.set_state("cp-k8s(lab)", "gurumeditation");
        destroy(&e, &dir, &lab, &[], true).unwrap();
        let left: Vec<String> = fake.vms.borrow().keys().cloned().collect();
        assert!(left.contains(&"w2-k8s(lab)".to_string()));
        assert!(
            !left.contains(&"cp-k8s(lab)".to_string())
                && !left.contains(&"w1-k8s(lab)".to_string())
        );
        assert_eq!(
            State::load(&dir).unwrap().nodes.keys().collect::<Vec<_>>(),
            ["w2-k8s"]
        );
    }

    #[test]
    fn restore_works_from_saved_and_stuck_vms() {
        let (fake, roots, dir, lab) = running("restore-odd");
        let (e, _) = env(&fake, roots, &[], true);
        snapshot_save(&e, &dir, &lab, &["base".to_string()], false).unwrap();
        fake.set_state("cp-k8s(lab)", "gurumeditation");
        fake.set_state("w1-k8s(lab)", "saved");
        fake.log.borrow_mut().clear();
        snapshot_restore(&e, &dir, &lab, &["base".to_string()], true, true).unwrap();
        let l = fake.log.borrow().clone();
        let pos = |s: &str| {
            l.iter()
                .position(|x| x == s)
                .unwrap_or_else(|| panic!("{s}: {l:?}"))
        };
        assert!(
            pos("controlvm uuid-cp-k8s(lab) poweroff")
                < pos("snapshot uuid-cp-k8s(lab) restore base")
        );
        assert!(
            pos("discardstate uuid-w1-k8s(lab)") < pos("snapshot uuid-w1-k8s(lab) restore base")
        );
    }

    #[test]
    fn halt_asks_again_while_virtualbox_is_not_ready() {
        let (fake, roots, dir, lab) = running("halt-notready");
        fake.set_state("w1-k8s(lab)", "poweroff");
        fake.set_state("w2-k8s(lab)", "poweroff");
        let (mut e, _) = env(&fake, roots, &[], true);
        e.graceful_halt = Duration::from_secs(2);
        // 정상 종료를 보낸 뒤 첫 상태 조회가 실패한다
        let not_ready = fake.not_ready.clone();
        e.connect = Box::new(move |port| {
            not_ready.set(1);
            Ok(Box::new(FakeRemote {
                port,
                log: GuestLog::default(),
            }) as Box<dyn guest::Remote>)
        });
        halt(&e, &dir, &lab, &[], false).unwrap();
        assert!(fake.has("controlvm uuid-cp-k8s(lab) poweroff"));
    }

    #[test]
    fn halt_waits_longer_than_the_guest_waits_for_containers() {
        assert!(guest::STOP_WAIT + Duration::from_secs(20) <= GRACEFUL_HALT);
    }

    #[test]
    fn halt_does_not_wait_when_ssh_is_down() {
        let (fake, roots, dir, lab) = running("halt-nossh");
        let (mut e, _) = env(&fake, roots, &[], true);
        e.graceful_halt = Duration::from_secs(30);
        e.connect = Box::new(|_| Err("접속 실패".into()));
        let start = Instant::now();
        halt(&e, &dir, &lab, &[], false).unwrap();
        assert!(start.elapsed() < Duration::from_secs(5));
        assert_eq!(
            fake.log
                .borrow()
                .iter()
                .filter(|x| x.ends_with(" poweroff"))
                .count(),
            3
        );
    }

    // 연결이 끊긴 디스크가 남아 있으면 VirtualBox가 그 부모 디스크를 지우지 못해 VM을 지우다 실패한다
    #[test]
    fn destroy_first_removes_disks_that_nothing_uses() {
        let (fake, roots, dir, lab) = running("destroy-lost");
        let disk = |uuid: &str, parent: &str| {
            format!("UUID: {uuid}\nParent UUID: {parent}\nState: created\nLocation: /vms/cp-k8s(lab)/Snapshots/{uuid}.vmdk\n\n")
        };
        // 시험 서버의 VM에 연결된 디스크는 이름이 "disk"다
        *fake.hdds.borrow_mut() = disk("g1", "base") + &disk("lost", "g1") + &disk("disk", "g1");
        let (e, _) = env(&fake, roots, &[], true);
        destroy(&e, &dir, &lab, &[], true).unwrap();
        let log = fake.log.borrow();
        let pos = |s: &str| {
            log.iter()
                .position(|x| x == s)
                .unwrap_or_else(|| panic!("{s}: {log:?}"))
        };
        assert!(
            pos("closemedium disk lost --delete") < pos("unregistervm uuid-cp-k8s(lab) --delete"),
            "{log:?}"
        );
        assert_eq!(
            log.iter().filter(|x| x.starts_with("closemedium")).count(),
            1
        );
    }

    #[test]
    fn destroy_reports_declined_answers() {
        let (fake, roots, dir, lab) = running("declined");
        let (mut e, _) = env(&fake, roots, &[], true);
        e.confirm = Box::new(|_| Ok(false));
        let a = destroy(&e, &dir, &lab, &[], false).unwrap();
        assert_eq!(
            a,
            Declined {
                declined: 3,
                asked: 3
            }
        );
        e.confirm = Box::new(|q| Ok(q.starts_with("w2-k8s")));
        let a = destroy(&e, &dir, &lab, &[], false).unwrap();
        assert_eq!(
            a,
            Declined {
                declined: 2,
                asked: 3
            }
        );
        assert_eq!(
            destroy(&e, &dir, &lab, &[], true).unwrap(),
            Declined::default()
        );
    }
}
