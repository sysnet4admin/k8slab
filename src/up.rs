//! `k8slab up`. 설계와 근거는 `docs/up.md`에 있다.
//!
//! VM 만들기(연결 복제), 네트워크, 부팅, SSH 로그인 대기, 게스트 설정(호스트 이름, 고정 IP), 프로비저닝, 상태 기록.
//! box가 캐시에 없으면 카탈로그에서 받는다. reboot와 추가 디스크는 4단계에서 더한다.

use crate::boxes::{self, BoxDir};
use crate::guest::{self, Remote};
use crate::lab::{self, Lab, Node};
use crate::progress::{self, display_width, pad, Step, Ui};
use crate::state::{NodeState, Provision, State};
use crate::vbox::{self, CloneTo, Runner, Vbox, VmInfo, VmState};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// `up`의 옵션
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// 올릴 노드 이름. 비어 있으면 모두
    pub names: Vec<String>,
    pub no_provision: bool,
}

/// SSH 로그인 대기. 포트, 기다릴 시간, VM이 아직 실행 중인지 확인하는 함수를 받는다
pub type WaitSsh = Box<dyn Fn(u16, Duration, &dyn Fn() -> bool) -> Result<(), String>>;

/// 로그인한 SSH 연결을 연다. 포트를 받는다
pub type Connect = Box<dyn Fn(u16) -> Result<Box<dyn Remote>, String>>;

/// 질문을 보여 주고 답이 y인지 돌려준다
pub type Confirm = Box<dyn Fn(&str) -> Result<bool, String>>;

/// Windows 하이퍼바이저를 켜는 설정과 지금 켜져 있는지. 읽지 못한 설정은 빠진다
pub type HostSettings = Box<dyn Fn() -> Vec<(&'static str, bool)>>;

/// 안내를 보여 주고 그대로 진행할지 묻는다. 입력이 터미널이 아니면 묻지 않고 진행한다(true)
pub type AskContinue = Box<dyn Fn(&str) -> bool>;

/// 실행 환경(VBoxManage, 포트 확인, SSH 대기). 시험에서는 가짜로 바꾼다
pub struct Env<R: Runner> {
    pub vbox: Vbox<R>,
    /// box를 찾을 곳
    pub box_roots: Vec<PathBuf>,
    /// `arm64` 또는 `amd64`
    pub arch: &'static str,
    /// macOS는 `hostonlynet`, 그 밖에는 `hostonlyif`
    pub host_only_net: bool,
    /// 호스트의 그 포트를 다른 프로그램이 사용 중인지
    pub port_busy: Box<dyn Fn(u16) -> bool>,
    pub wait_ssh: WaitSsh,
    pub connect: Connect,
    /// `up`의 진행 화면
    pub ui: Box<dyn Ui>,
    /// 지금 시각(초). netplan 임시 파일 이름에 사용한다
    pub now: Box<dyn Fn() -> u64>,
    /// `halt`가 정상 종료를 기다리는 시간(베이그런트 `graceful_halt_timeout` 60초)
    pub graceful_halt: Duration,
    /// 사용자에게 묻고 답이 y인지 돌려준다(`destroy`)
    pub confirm: Confirm,
    /// 새 VM의 UUID를 정한다(VM 이름을 받는다)
    pub new_uuid: Box<dyn Fn(&str) -> String>,
    /// Windows 하이퍼바이저가 켜져 있는지. 켜져 있으면 VirtualBox가 Hyper-V를 거쳐(NEM) VM을 실행한다
    pub hypervisor: bool,
    /// 하이퍼바이저가 켜져 있을 때 어느 설정이 켰는지 읽는다
    pub host_settings: HostSettings,
    /// 하이퍼바이저가 켜져 있을 때 그대로 진행할지 묻는다
    pub ask_continue: AskContinue,
}

/// SSH 로그인을 기다리는 시간
const SSH_LIMIT: Duration = Duration::from_secs(300);

/// Windows 하이퍼바이저가 켜져 있을 때 알리는 문구. 이때 VirtualBox 7.2와 Windows 10에서 CPU가 여러 개인 Ubuntu box의
/// 부팅이 initramfs에서 멈추는 것을 확인했다(베이그런트도 같다). k8slab은 CPU 1개로 부팅한 뒤 늘린다([`hot_add_cpus`])
pub const HYPERVISOR_HINT: &str = "The Windows hypervisor (Hyper-V, Virtual Machine Platform, WSL2, and others) is on, so VirtualBox runs VMs through Hyper-V. VMs are slower then and may hang while booting, so k8slab boots VMs that have more than 1 CPU with 1 CPU and adds the rest afterwards. If a VM still does not boot, run `optionalfeatures` to open Windows Features, turn off Hyper-V, Virtual Machine Platform, and Windows Hypervisor Platform, and restart the PC.";

/// Windows 하이퍼바이저를 켜는 설정. PowerShell 출력의 이름과 보여 줄 이름이다. 권장 값은 모두 꺼짐이다
pub const HOST_SETTINGS: [(&str, &str); 6] = [
    ("Microsoft-Hyper-V-All", "Hyper-V"),
    ("VirtualMachinePlatform", "Virtual Machine Platform"),
    ("HypervisorPlatform", "Windows Hypervisor Platform"),
    ("Containers-DisposableClientVM", "Windows Sandbox"),
    ("HypervisorEnforcedCodeIntegrity", "Memory integrity"),
    ("CredentialGuard", "Credential Guard"),
];

/// [`HOST_SETTINGS`]를 읽는 PowerShell 스크립트. 관리자 권한 없이 읽힌다(Windows 10 22H2에서 약 1.5초).
/// `이름=1`이면 켜짐이다. Windows Home처럼 없는 기능은 줄이 없다
pub const HOST_SETTINGS_PS: &str = r#"$ErrorActionPreference = 'SilentlyContinue'
Get-CimInstance Win32_OptionalFeature -Filter "Name='Microsoft-Hyper-V-All' OR Name='VirtualMachinePlatform' OR Name='HypervisorPlatform' OR Name='Containers-DisposableClientVM'" | ForEach-Object { $_.Name + '=' + [int]($_.InstallState -eq 1) }
foreach ($k in 'HypervisorEnforcedCodeIntegrity', 'CredentialGuard') { $k + '=' + [int]((Get-ItemProperty "HKLM:\SYSTEM\CurrentControlSet\Control\DeviceGuard\Scenarios\$k").Enabled -eq 1) }
"#;

/// [`HOST_SETTINGS_PS`]의 출력을 [`HOST_SETTINGS`] 순서의 (보여 줄 이름, 켜짐)으로 바꾼다
pub fn parse_host_settings(out: &str) -> Vec<(&'static str, bool)> {
    let read: BTreeMap<&str, &str> = out
        .lines()
        .filter_map(|l| l.trim().split_once('='))
        .collect();
    HOST_SETTINGS
        .iter()
        .filter_map(|(key, label)| read.get(key).map(|v| (*label, *v == "1")))
        .collect()
}

/// Windows 하이퍼바이저가 켜져 있을 때 보여 줄 안내. 설정마다 지금 값과 권장 값을 표로 보여 주고, 그대로 진행하면 어떻게 되는지와
/// 권장 상태로 바꾸는 방법을 절로 나눈다(apt, terraform처럼 질문은 빈 줄 뒤에 따로 묻는다). 줄은 80칸 안으로 둔다
pub fn hypervisor_notice(settings: &[(&str, bool)]) -> String {
    let mut l: Vec<String> = vec!["==> Check: Windows hypervisor is on".into(), String::new()];
    if settings.is_empty() {
        l.push("    Could not read which setting turned on the hypervisor.".into());
    } else {
        let w = settings
            .iter()
            .map(|(n, _)| display_width(n))
            .max()
            .unwrap_or(0)
            .max(display_width("Setting"));
        l.push(format!("    {}  Current  Recommended", pad("Setting", w)));
        for (name, on) in settings {
            l.push(format!(
                "    {}  {}  Off",
                pad(name, w),
                pad(if *on { "On" } else { "Off" }, display_width("Current"))
            ));
        }
    }
    l.push(String::new());
    l.push("    If you continue anyway".into());
    l.push("      - VMs are slower (4-node lecture lab: about 15-18m instead of 13m).".into());
    l.push("      - VMs with 2 or more CPUs boot with 1 CPU, then k8slab adds the rest.".into());
    l.push(String::new());
    l.push("    To switch to the recommended settings".into());
    let on = |n: &str| settings.iter().any(|(x, o)| *x == n && *o);
    if !settings.is_empty() && !settings.iter().any(|(_, o)| *o) {
        l.push("      Found no setting that is on. Another setting, such as".into());
        l.push("      hypervisorlaunchtype in bcdedit, may have turned on the hypervisor.".into());
    } else {
        l.push(
            "      Run `optionalfeatures` to open Windows Features, turn off the settings".into(),
        );
        l.push("      that are on, and restart the PC.".into());
    }
    if on("Memory integrity") {
        l.push(
            "      To turn off Memory integrity, run `start windowsdefender://coreisolation`."
                .into(),
        );
    }
    if on("Credential Guard") {
        l.push("      Turn off Credential Guard with Group Policy or the registry.".into());
    }
    l.push("      If you use WSL2 or Docker Desktop, keep Virtual Machine Platform on.".into());
    l.join("\n")
}

/// Windows 하이퍼바이저가 켜져 있을 때 [`hypervisor_notice`]를 보여 주고 그대로 진행할지 묻는다
fn confirm_hypervisor<R: Runner>(env: &Env<R>) -> Result<(), String> {
    if (env.ask_continue)(&hypervisor_notice(&(env.host_settings)())) {
        Ok(())
    } else {
        Err("Canceled. Change the settings, restart the PC, and run `k8slab up` again.".into())
    }
}

/// `1 node`, `2 nodes`
fn node_count(n: usize) -> String {
    if n == 1 {
        "1 node".into()
    } else {
        format!("{n} nodes")
    }
}

/// 실습 폴더인지(k8slabfile이나 Vagrantfile이 있는지)
pub fn has_lab(dir: &Path) -> bool {
    dir.join("k8slabfile").is_file() || dir.join("Vagrantfile").is_file()
}

/// 폴더의 설정을 읽는다. k8slabfile이 있으면 그것을, 없으면 Vagrantfile을 읽는다
pub fn load_lab(dir: &Path) -> Result<Lab, String> {
    let read = |p: &Path| {
        std::fs::read_to_string(p).map_err(|e| format!("failed to read {}: {e}", p.display()))
    };
    let k = dir.join("k8slabfile");
    if k.is_file() {
        return lab::parse(&read(&k)?).map_err(|e| format!("{}: {e}", k.display()));
    }
    let v = dir.join("Vagrantfile");
    if v.is_file() {
        return lab::from_vagrantfile(&read(&v)?)
            .map(|(l, _)| l)
            .map_err(|e| format!("{}: {e}", v.display()));
    }
    Err(format!(
        "No k8slabfile or Vagrantfile in {}. Run this command in a lab folder.",
        dir.display()
    ))
}

/// VM 이름이 없는 노드의 VirtualBox 이름. 베이그런트처럼 `<폴더>_<노드>`에서 영문, 숫자, `-`, `_` 밖의 글자를 뺀다
/// (`action/set_name.rb`. 베이그런트는 시각과 난수를 더 붙인다)
pub fn default_vm_name(folder: &str, node: &str) -> String {
    format!("{folder}_{node}")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect()
}

/// SSH 포트를 정한다. 지정한 포트(없으면 2222)가 사용 중이면 2200~2250에서 가장 낮은 빈 포트.
/// 돌려주는 bool은 지정한 포트에서 바뀌었는지다(`action/builtin/handle_forwarded_port_collisions.rb`).
/// 부팅할 때마다 다시 정한다. 새로 복제한 VM에는 box의 기본 규칙(ssh 2222)이 따라오므로 VM의 규칙은 참고하지 않는다
pub fn choose_port(
    configured: Option<u16>,
    in_use: &dyn Fn(u16) -> bool,
) -> Result<(u16, bool), String> {
    let first = configured.unwrap_or(2222);
    if !in_use(first) {
        return Ok((first, false));
    }
    (2200..=2250)
        .find(|p| !in_use(*p))
        .map(|p| (p, true))
        .ok_or_else(|| {
            format!("SSH port {first} is in use, and no port from 2200 to 2250 is free.")
        })
}

/// IP의 /24 대역(앞 3자리)
fn subnet(ip: Ipv4Addr) -> [u8; 3] {
    let o = ip.octets();
    [o[0], o[1], o[2]]
}

fn subnet_text(s: [u8; 3]) -> String {
    format!("{}.{}.{}", s[0], s[1], s[2])
}

/// 마스크를 적용한 네트워크 주소
fn network(ip: Ipv4Addr, mask: Ipv4Addr) -> u32 {
    u32::from(ip) & u32::from(mask)
}

/// 노드들이 사용하는 대역마다 호스트 전용 네트워크를 찾고 없으면 만든다. 대역 → 네트워크(어댑터) 이름
///
/// 대역 충돌은 베이그런트와 같게 판단한다(`action/network.rb`, `driver/version_7_0.rb`의 `read_bridged_interfaces`).
/// 호스트 네트워크의 네트워크 주소가 실습 대역과 같고 꺼져 있지 않으면 충돌이다. macOS에서는 이미 있는 호스트 전용
/// 네트워크와 같은 대역의 인터페이스를 뺀다(실습 VM이 실행 중이면 VirtualBox의 `bridge100`이 192.168.1.1로 보인다).
fn ensure_networks<R: Runner>(
    env: &Env<R>,
    nodes: &[&Node],
) -> Result<BTreeMap<[u8; 3], String>, String> {
    let mut subnets: Vec<[u8; 3]> = nodes.iter().filter_map(|n| n.ip).map(subnet).collect();
    subnets.sort();
    subnets.dedup();
    if subnets.is_empty() {
        return Ok(BTreeMap::new());
    }
    let existing = if env.host_only_net {
        env.vbox.host_only_nets()?
    } else {
        env.vbox.host_only_ifs()?
    };
    let bridged: Vec<_> = env
        .vbox
        .bridged()?
        .into_iter()
        .filter(|b| {
            !(env.host_only_net
                && existing
                    .iter()
                    .any(|h| network(h.ip, h.mask) == network(b.ip, b.mask)))
        })
        .collect();
    let mut out = BTreeMap::new();
    for s in subnets {
        let lab_net = u32::from(Ipv4Addr::new(s[0], s[1], s[2], 0));
        if let Some(b) = bridged
            .iter()
            .find(|b| b.up && network(b.ip, b.mask) == lab_net)
        {
            return Err(format!(
                "A host network ({name}, {ip}) already uses {subnet}.0/24. If it overlaps with the host-only network, you cannot reach the VMs.",
                subnet = subnet_text(s),
                name = b.name,
                ip = b.ip
            ));
        }
        let mask24 = Ipv4Addr::new(255, 255, 255, 0);
        if let Some(h) = existing
            .iter()
            .find(|h| h.mask == mask24 && subnet(h.ip) == s)
        {
            if env.host_only_net && !h.has_dhcp_range() {
                widen_host_only_net(env, h, s)?;
            }
            out.insert(s, h.name.clone());
            continue;
        }
        let name = if env.host_only_net {
            let name = format!("k8slab-{}", subnet_text(s));
            env.vbox
                .create_host_only_net(&name, Ipv4Addr::new(s[0], s[1], s[2], 0))?;
            name
        } else {
            env.vbox
                .create_host_only_if(Ipv4Addr::new(s[0], s[1], s[2], 1))?
        };
        env.ui.note(&format!(
            "==> Created host-only network {name} ({}.0/24)",
            subnet_text(s)
        ));
        out.insert(s, name);
    }
    Ok(out)
}

/// macOS: DHCP 범위가 빈 호스트 전용 네트워크(베이그런트와 k8slab 0.2.2까지 만든 .0~.0)를 .1~.254로 넓힌다. macOS 27.3은
/// 범위가 빈 망을 띄우지 못한다(`HostOnly::has_dhcp_range`). 그 망에 연결된 VM이 실행 중이면 그대로 둔다. 빈 범위로도 망을
/// 띄우는 macOS라는 뜻이고 같은 망에 범위가 다른 VM이 붙으면 vmnet이 거절할 수 있기 때문이다. 실행 중인 VM의 정보를 읽지
/// 못해도 그대로 둔다
fn widen_host_only_net<R: Runner>(
    env: &Env<R>,
    h: &vbox::HostOnly,
    s: [u8; 3],
) -> Result<(), String> {
    for (_, uuid) in env.vbox.running_vms()? {
        match env.vbox.info(&uuid) {
            Ok(None) => {}
            Ok(Some(i)) if !i.host_only_nets.contains(&h.name) => {}
            _ => return Ok(()),
        }
    }
    env.vbox
        .set_host_only_range(&h.name, Ipv4Addr::new(s[0], s[1], s[2], 0))?;
    let t = subnet_text(s);
    env.ui.note(&format!(
        "==> Widened host-only network {} to {t}.1-{t}.254",
        h.name
    ));
    env.ui
        .note("    macOS 27.3 does not start a host-only network that has no DHCP addresses.");
    Ok(())
}

/// VirtualBox 관리자 창의 VM 목록에서 숨기는 값(VM의 extradata). VBoxManage와 VirtualBox의 동작에는 영향이 없다
const HIDE_FROM_MANAGER: &str = "GUI/HideFromManager";

/// 기본 VM의 이름은 모두 이렇게 끝난다
const BASE_SUFFIX: &str = "-base(k8slab)";

/// 기본 VM은 실습 VM의 원본일 뿐 직접 다룰 VM이 아니므로 관리자 창의 목록에서 숨긴다. 노드를 새로 만들 때만 숨기면 이전 버전으로 만든
/// 실습을 계속 사용하는 동안에는 그대로 보이므로 `up`할 때마다 본다. 값이 이미 있으면(사용자가 다시 보이게 한 경우 등) 그대로 둔다. 화면
/// 표시일 뿐이라 실패해도 계속한다
fn hide_bases<R: Runner>(env: &Env<R>) {
    for (name, _) in env.vbox.vms().unwrap_or_default() {
        if name.ends_with(BASE_SUFFIX)
            && matches!(env.vbox.extradata(&name, HIDE_FROM_MANAGER), Ok(None))
        {
            let _ = env.vbox.set_extradata(&name, HIDE_FROM_MANAGER, "true");
        }
    }
}

/// box를 1번 가져와 스냅샷 `base`를 둔 기본 VM. 기본 VM은 부팅하거나 지우지 않는다
fn ensure_base<R: Runner>(env: &Env<R>, lab: &Lab, b: &BoxDir) -> Result<String, String> {
    let short = lab.box_name.rsplit('/').next().unwrap_or(&lab.box_name);
    let name = format!("{short}-{}-{}{BASE_SUFFIX}", b.version, b.arch);
    if env.vbox.info(&name)?.is_none() && !recover_base(env, &name)? {
        env.ui.info(&format!("Importing base VM {name}"));
        env.vbox
            .import(&b.ovf().to_string_lossy(), &name, "/k8slab-base")
            .map_err(|e| leftover_hint(e, &name))?;
    }
    if !env.vbox.has_snapshot(&name, "base")? {
        env.vbox.take_snapshot(&name, "base")?;
    }
    Ok(name)
}

/// 기본 VM의 등록은 없는데 그 폴더가 남아 있을 때 정리한다. 다시 등록해 살렸으면 true, 가져와야 하면 false다.
///
/// 이런 상태가 되는 경우: 실습 VM이 있을 때 기본 VM을 지우면 VirtualBox는 디스크를 지키고 등록만 지운다. 그 뒤 마지막 실습 VM을
/// 지우면 디스크도 지워지고 설정 파일만 남는다. 가져오다 중단해도 파일이 남는다. 어느 쪽이든 그대로 가져오면 "already exists"로
/// 실패한다.
/// - 설정 파일과 디스크가 있으면 다시 등록한다. 실습 VM이 그 디스크를 계속 사용하고 새 노드도 거기서 복제한다. 지워진 현재 상태
///   디스크는 스냅숏 `base`로 되돌려 다시 만든다.
/// - 아니면 남은 파일과 디스크 목록의 항목을 치운다. 다른 VM의 디스크가 이 폴더의 디스크에서 이어져 있으면 치우지 않고 멈춘다.
fn recover_base<R: Runner>(env: &Env<R>, name: &str) -> Result<bool, String> {
    let Some(root) = env.vbox.machine_folder()? else {
        return Ok(false);
    };
    let dir = root.join("k8slab-base").join(name);
    if !dir.is_dir() {
        return Ok(false);
    }
    let cfg = dir.join(format!("{name}.vbox"));
    let has_disk = std::fs::read_dir(&dir).is_ok_and(|entries| {
        entries
            .filter_map(Result::ok)
            .any(|e| e.path().extension().is_some_and(|x| x == "vmdk"))
    });
    if cfg.is_file() && has_disk && env.vbox.register(&cfg.to_string_lossy()).is_ok() {
        let mine = |env: &Env<R>| -> Result<Vec<vbox::Disk>, String> {
            Ok(env
                .vbox
                .disks()?
                .into_iter()
                .filter(|d| d.location.starts_with(&dir))
                .collect())
        };
        if env.vbox.has_snapshot(name, "base")? {
            // 파일까지 지우려 했으면 VirtualBox가 기본 VM의 현재 상태 디스크를 지웠다. 스냅숏으로 되돌리면 다시 만들어진다.
            // 실습 VM의 디스크는 스냅숏의 디스크에서 이어져 있어 영향이 없다
            if mine(env)?.iter().any(|d| !d.usable()) {
                let _ = env.vbox.restore_snapshot(name, "base");
            }
            let disks = mine(env)?;
            if !disks.is_empty() && disks.iter().all(vbox::Disk::usable) {
                env.ui
                    .info(&format!("Registered base VM {name} again from its files"));
                return Ok(true);
            }
        }
        env.vbox.unregister(name)?;
    }
    let disks = env.vbox.disks()?;
    let in_use = disks
        .iter()
        .any(|d| !d.location.starts_with(&dir) && d.descends_from(&dir, &disks));
    if in_use {
        // 설정 파일이 없거나 다시 등록해도 디스크가 온전하지 않은 경우다
        return Err(format!(
            "base VM {name} was removed from VirtualBox while lab VMs still use its disk ({}), so new VMs cannot be \
             created. Existing VMs still start with `k8slab up` in their lab folder. To create VMs again, run \
             `k8slab destroy -f` in the folders of the labs that have VMs, then run `k8slab up`",
            dir.display()
        ));
    }
    // 차이 디스크를 원본보다 먼저 목록에서 뺀다
    let mut mine: Vec<_> = disks
        .iter()
        .filter(|d| d.location.starts_with(&dir))
        .collect();
    mine.sort_by_key(|d| d.parent.is_none());
    for d in mine {
        env.vbox.close_disk(&d.uuid)?;
    }
    std::fs::remove_dir_all(&dir)
        .map_err(|e| format!("failed to remove {}: {e}", dir.display()))?;
    env.ui
        .info(&format!("Removed leftover files of base VM {name}"));
    Ok(false)
}

/// [`recover_base`]가 정리하지 못한 경우의 안내(VM 폴더를 알아내지 못했을 때 등).
/// 기본 VM의 등록은 없는데 그 폴더에 파일이 남아 있으면 가져오기가 "already exists"로 실패한다. 가져오다 중단했거나 실습 VM이
/// 있을 때 기본 VM을 지운 경우다(VirtualBox는 등록만 지우고 디스크는 남긴다). 실습 VM이 그 디스크를 사용하고 있을 수 있으므로
/// 파일을 지우지 않고 어디를 볼지 알린다
fn leftover_hint(e: String, name: &str) -> String {
    if !(e.contains("ALREADY_EXISTS") || e.contains("already exists")) {
        return e;
    }
    format!(
        "{e}\nFiles of an earlier base image are left in the VirtualBox VM folder (k8slab-base/{name}). \
         If no k8slab lab VMs exist, delete that folder and run `k8slab up` again."
    )
}

/// 노드를 부팅할 때마다 다시 적용하는 VM 설정(`modifyvm` 인자)
fn boot_settings(
    lab: &Lab,
    node: &Node,
    nets: &BTreeMap<[u8; 3], String>,
    host_only_net: bool,
) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    let mut push = |xs: &[&str]| a.extend(xs.iter().map(|s| s.to_string()));
    if let Some(g) = &lab.group {
        push(&["--groups", g]);
    }
    if let Some(c) = node.cpus {
        push(&["--cpus", &c.to_string()]);
    }
    if let Some(m) = node.memory {
        push(&["--memory", &m.to_string()]);
    }
    push(&["--nic1", "nat"]);
    if let Some(ip) = node.ip {
        let net = &nets[&subnet(ip)];
        if host_only_net {
            push(&["--nic2", "hostonlynet", "--host-only-net2", net]);
        } else {
            push(&["--nic2", "hostonly", "--hostonlyadapter2", net]);
        }
        push(&["--nictype2", "82540EM", "--cableconnected2", "on"]);
    }
    // amd64 box의 VM에는 소리 장치가 켜져 있다. 실습에 필요 없고, Windows에서는 VM 프로세스가 전원을 끄다가 소리 장치
    // 모듈(MMDevAPI.dll)에서 죽어 오류 창을 닫을 때까지 `destroy`가 멈춘 일이 있다. 끄면 그 모듈을 불러오지 않는다
    push(&["--audio-enabled", "off"]);
    a
}

/// `up` 본체. `dir`은 실습 폴더(상태를 둔다)
/// 이름으로 노드를 고른다. 이름이 없으면 모든 노드(적힌 순서)
pub fn select<'a>(lab: &'a Lab, names: &[String]) -> Result<Vec<&'a Node>, String> {
    if names.is_empty() {
        return Ok(lab.nodes.iter().collect());
    }
    names
        .iter()
        .map(|n| {
            lab.nodes.iter().find(|x| &x.name == n).ok_or_else(|| {
                let all: Vec<_> = lab.nodes.iter().map(|x| x.name.as_str()).collect();
                format!("No such node: {n} (nodes: {})", all.join(", "))
            })
        })
        .collect()
}

/// 이 폴더가 만든 노드의 VM. 기록이 없거나 VirtualBox에 VM이 없으면 None(not created)이다. 다른 곳이 만든 같은 이름의
/// VM은 이 폴더의 VM으로 보지 않는다
pub fn existing_vm<R: Runner>(
    env: &Env<R>,
    state: &State,
    node: &Node,
) -> Result<Option<VmInfo>, String> {
    // UUID가 빈 기록(UUID를 미리 정하기 전의 기록)은 다음 `up`이 이어받는다. 이름으로 찾으면 다른 폴더의 VM일 수 있다
    match state.nodes.get(&node.name) {
        Some(s) if !s.uuid.is_empty() => env.vbox.info(&s.uuid),
        _ => Ok(None),
    }
}

pub fn up<R: Runner>(env: &Env<R>, dir: &Path, lab: &Lab, opts: &Options) -> Result<(), String> {
    let r = up_nodes(env, dir, lab, opts);
    if r.is_err() {
        // 지금 단계가 실패했다고 남기고 그 출력의 마지막 부분을 보여 준다. 오류 문구는 부른 쪽이 그 아래에 보여 준다
        env.ui.fail();
    }
    r
}

/// 노드 1대가 할 일의 번호(진행 화면의 단계)
struct Todo {
    boot: Option<usize>,
    provision: Vec<usize>,
}

/// 보통 걸리는 시간(초). Apple Silicon Mac에서 걸린 시간이고 이 PC의 기록이 쌓이면 그것을 사용한다
const NEW_VM_SECS: u64 = 20;
const START_SECS: u64 = 15;
const BASE_SECS: u64 = 20;

/// 할 일을 순서대로 적는다: box와 기본 VM(필요할 때), 노드마다 부팅과 프로비저닝
fn plan(
    found: &[(&Node, String, Option<VmInfo>)],
    state: &State,
    opts: &Options,
    base: Option<bool>,
) -> (Vec<Step>, Vec<Todo>) {
    let secs = |s: u64| Some(Duration::from_secs(s));
    let mut steps = Vec::new();
    if let Some(cached) = base {
        // box를 받는 시간은 네트워크마다 달라 어림하지 않는다(받는 동안에는 받은 만큼을 보여 준다)
        steps.push(Step {
            node: String::new(),
            label: if cached {
                "Prepare base VM".into()
            } else {
                "Download box and prepare base VM".into()
            },
            key: progress::key("", if cached { "base" } else { "base-download" }),
            expect: if cached { secs(BASE_SECS) } else { None },
        });
    }
    let mut todos = Vec::new();
    for (node, _, info) in found {
        let vm = info.as_ref().map(|i| &i.state);
        let (label, what, expect) = match vm {
            None => ("Create and boot VM", "boot", NEW_VM_SECS),
            // 앞 노드 차례에 미리 켰지만 게스트 설정 전에 멈춘 VM은 설정부터 하므로 단계를 둔다
            Some(VmState::Running) if state.nodes.get(&node.name).is_some_and(|s| s.early) => {
                ("Boot VM", "start", START_SECS)
            }
            Some(VmState::Running) => ("", "", 0),
            Some(VmState::Saved) => ("Start from saved state", "start", START_SECS),
            Some(VmState::Paused) => ("Resume VM", "resume", 1),
            _ => ("Boot VM", "start", START_SECS),
        };
        let boot = (!label.is_empty()).then(|| {
            steps.push(Step {
                node: node.name.clone(),
                label: label.into(),
                key: progress::key(&node.name, what),
                expect: secs(expect),
            });
            steps.len() - 1
        });
        let mut provision = Vec::new();
        if provisions(node, state, opts, vm) {
            for (i, p) in node.provision.iter().enumerate() {
                let (title, secs) = node.view.0.steps.get(i).cloned().unwrap_or_default();
                let name = provision_name(p);
                steps.push(Step {
                    node: node.name.clone(),
                    key: progress::key(&node.name, &format!("{}-{name}", i + 1)),
                    label: title.unwrap_or(name),
                    expect: secs.map(|s| Duration::from_secs(s.into())),
                });
                provision.push(steps.len() - 1);
            }
        }
        todos.push(Todo { boot, provision });
    }
    (steps, todos)
}

/// 이번에 프로비저닝할 노드인지. 처음 1번만 하고 일시 정지는 풀기만 한다
fn provisions(node: &Node, state: &State, opts: &Options, vm: Option<&VmState>) -> bool {
    let done = state
        .nodes
        .get(&node.name)
        .map(|s| s.provision)
        .unwrap_or_default();
    !opts.no_provision && done == Provision::None && vm != Some(&VmState::Paused)
}

fn provision_name(p: &lab::Provision) -> String {
    match p {
        lab::Provision::Script { path, .. } => path.clone(),
        lab::Provision::Inline { .. } => "inline script".into(),
        lab::Provision::Copy { source, to } => format!("{source} => {to}"),
    }
}

fn up_nodes<R: Runner>(env: &Env<R>, dir: &Path, lab: &Lab, opts: &Options) -> Result<(), String> {
    let nodes = select(lab, &opts.names)?;

    check_sources(dir, &nodes)?;

    let (major, minor) = env.vbox.version()?;
    if (major, minor) < (7, 1) {
        return Err(format!(
            "VirtualBox {major}.{minor} is not supported. Install VirtualBox 7.1 or later."
        ));
    }

    // 1. 노드마다 VM을 찾는다. 다른 곳이 만든 같은 이름의 VM이 있으면 네트워크나 box를 건드리기 전에 멈춘다
    let folder = dir
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut state = State::load(dir)?;
    let mut found: Vec<(&Node, String, Option<VmInfo>)> = Vec::new();
    let mut recreated: Vec<&str> = Vec::new();
    for node in nodes.iter().copied() {
        let vm_name = node
            .vm_name
            .clone()
            .unwrap_or_else(|| default_vm_name(&folder, &node.name));
        let unfinished = state
            .nodes
            .get(&node.name)
            .is_some_and(|s| s.provision == Provision::Started);
        let info = find_vm(env, dir, &mut state, node, &vm_name, !opts.no_provision)?;
        if unfinished && info.is_none() {
            recreated.push(&node.name);
        }
        found.push((node, vm_name, info));
    }
    // 0.3.1이 만든 VM은 관리자 창에 숨겨져 있다
    let mut shown = false;
    for (_, _, info) in &found {
        shown |= info.as_ref().is_some_and(|i| show_in_manager(env, &i.uuid));
    }
    if shown {
        env.ui
            .note("==> Lab VMs are no longer hidden in VirtualBox Manager (reopen it to see them)");
    }
    // 다시 만든 노드보다 뒤에 있는데 이미 프로비저닝을 마친 노드(이름을 골라 `up`한 경우)는 옛 VM을 보고 설정했을 수 있다
    for r in &recreated {
        let at = lab.nodes.iter().position(|n| n.name == *r).unwrap_or(0);
        for n in &lab.nodes[at + 1..] {
            if state
                .nodes
                .get(&n.name)
                .is_some_and(|s| s.provision == Provision::Done)
            {
                env.ui.note(&format!(
                    "==> {}: Provisioned before {r} was recreated. If it does not work, run `k8slab destroy -f {}`, \
                     then run `k8slab up` again.",
                    n.name, n.name
                ));
            }
        }
    }

    for (node, _, info) in &found {
        if let Some(i) = info {
            check_disk(node, i)?;
        }
    }

    // 부팅할 VM이 있으면 네트워크와 box를 건드리기 전에 Windows 하이퍼바이저 설정을 보여 주고 묻는다
    if env.hypervisor
        && found
            .iter()
            .any(|(_, _, i)| !matches!(i, Some(i) if i.state == VmState::Running))
    {
        confirm_hypervisor(env)?;
    }

    // 2. 네트워크
    let nets = ensure_networks(env, &nodes)?;

    // 3. box와 기본 VM은 새로 만들 노드가 있을 때만 준비한다(베이그런트도 VM이 없을 때만 box를 찾는다)
    let need_base = found.iter().any(|(_, _, i)| i.is_none());
    let cached = if need_base {
        boxes::find_cached(
            &env.box_roots,
            &lab.box_name,
            lab.box_version.as_deref(),
            env.arch,
        )
    } else {
        None
    };
    let (steps, todos) = plan(&found, &state, opts, need_base.then_some(cached.is_some()));
    let busy = !steps.is_empty();
    if busy {
        let title = match &lab.title.0 {
            Some(t) => format!("{t}, {}", node_count(found.len())),
            None => node_count(found.len()),
        };
        env.ui.plan(dir, &title, steps);
    }
    let base = if need_base {
        env.ui.start(0);
        let b = match cached {
            Some(b) => b,
            // 받은 box는 첫 곳(~/.k8slab/boxes)에 둔다
            None => boxes::fetch(
                env.box_roots
                    .first()
                    .ok_or("Could not find the home folder to store the box in.")?,
                &lab.box_name,
                lab.box_url.as_deref(),
                lab.box_version.as_deref(),
                env.arch,
                &*env.ui,
            )?,
        };
        let name = ensure_base(env, lab, &b)?;
        env.ui.done(0);
        Some((name, b))
    } else {
        None
    };
    hide_bases(env);

    // 다른 실행 중인 VM이 포워딩하는 포트
    let mut others: HashSet<u16> = HashSet::new();
    for (_, uuid) in env.vbox.running_vms()? {
        if let Some(i) = env.vbox.info(&uuid)? {
            others.extend(i.forwards.iter().map(|f| f.host_port));
        }
    }

    // 4. 노드마다 만들고 부팅하고 프로비저닝한다. 워커의 join은 컨트롤 플레인이 끝나 있어야 하므로 1대씩 끝까지 한다
    let mut taken: HashSet<u16> = HashSet::new();
    // CPU를 부팅 뒤에 꽂은 노드. 끝에 VM 안에서 reboot하지 않도록 알린다
    let mut hot_added: Vec<&str> = Vec::new();
    let count = found.len();
    let first = found.first().map(|(n, _, _)| n.name.clone());
    // 미리 켠 노드의 번호와 SSH 포트
    let mut early: HashMap<usize, u16> = HashMap::new();
    for k in 0..count {
        let (node, vm_name) = (found[k].0, found[k].1.clone());
        let info = found[k].2.take();
        let todo = &todos[k];
        if let Some(b) = todo.boot {
            env.ui.start(b);
        }
        let info = match info {
            Some(i) => i,
            None => {
                let (base_vm, b) = base
                    .as_ref()
                    .expect("the base VM is ready when there are nodes to create");
                create(
                    env,
                    dir,
                    &mut state,
                    node,
                    &vm_name,
                    lab.group.as_deref(),
                    (base_vm, b),
                )?
            }
        };
        if env.hypervisor && node.cpus.or(info.cpus).unwrap_or(1) > 1 {
            hot_added.push(&node.name);
        }
        let provision = state
            .nodes
            .get(&node.name)
            .map(|s| s.provision)
            .unwrap_or_default();
        let in_use = |p: u16| taken.contains(&p) || others.contains(&p) || (env.port_busy)(p);
        // 베이그런트 action_start: 실행 중이면 프로비저닝만, 저장됨이면 다시 시작하고 프로비저닝,
        // 일시 정지면 풀기만, 그 밖에는 부팅하고 게스트 설정(호스트 이름, 고정 IP) 뒤 프로비저닝
        let provision_now = provisions(node, &state, opts, Some(&info.state));
        let was_early = state.nodes.get(&node.name).is_some_and(|s| s.early);
        let ahead = early.remove(&k);
        // 부팅할 VM이면 SSH 포트부터 정한다. 다음 노드보다 먼저 정해 포트를 적힌 순서대로 배정한다(베이그런트와 같다)
        let prepared = if ahead.is_none()
            && !matches!(
                info.state,
                VmState::Running | VmState::Saved | VmState::Paused
            ) {
            let p = prepare(env, lab, node, &nets, &info, &in_use)?;
            taken.insert(p);
            Some(p)
        } else {
            None
        };
        // 이 노드를 기다리고 프로비저닝하는 동안 다음 노드의 VM을 부팅해 둔다. 순서와 결과는 그대로다. 하이퍼바이저가 켜진
        // Windows PC에서는 CPU가 바쁘면 VM이 멈추므로 하지 않는다. 이 노드에서 오류로 멈추면 미리 켠 VM을 끈다
        let mut guard = Early {
            vbox: &env.vbox,
            uuid: None,
        };
        let next = k + 1;
        if !env.hypervisor
            && next < count
            && todos[next].boot.is_some()
            && found[next]
                .2
                .as_ref()
                .is_none_or(|i| matches!(i.state, VmState::PowerOff | VmState::Aborted))
        {
            let in_use = |p: u16| taken.contains(&p) || others.contains(&p) || (env.port_busy)(p);
            let (n, vm) = (found[next].0, found[next].1.clone());
            let (i, p) = start_early(
                env,
                dir,
                &mut state,
                lab,
                &nets,
                base.as_ref(),
                n,
                &vm,
                found[next].2.take(),
                &in_use,
            )?;
            taken.insert(p);
            early.insert(next, p);
            guard.uuid = Some(i.uuid.clone());
            found[next].2 = Some(i);
        }
        let in_use = |p: u16| taken.contains(&p) || others.contains(&p) || (env.port_busy)(p);
        let (port, configure) = match (ahead, prepared, &info.state) {
            // 앞 노드 차례에 켠 VM: SSH를 기다려 설정한다
            (Some(p), _, _) => {
                env.ui.info(&format!("Waiting for SSH (127.0.0.1:{p})"));
                wait(env, &info.uuid, p)?;
                (Some(p), true)
            }
            (None, Some(p), _) => {
                start_and_wait(env, node, &info, p)?;
                (Some(p), true)
            }
            (None, None, VmState::Running) => {
                // 지난 `up`이 미리 켰지만 게스트 설정 전에 멈춘 VM이면 설정부터 한다
                if !was_early {
                    env.ui
                        .note(&format!("==> {}: VM is already running", node.name));
                }
                let port = ssh_port_of(&info);
                if let (true, Some(p)) = (provision_now || was_early, port) {
                    wait(env, &info.uuid, p)?;
                }
                (port, was_early)
            }
            (None, None, VmState::Saved) => {
                // 저장된 VM은 규칙을 바꿀 수 없다. 포트가 사용 중이면 멈춘다(베이그런트 action_resume)
                let port = ssh_port_of(&info);
                if let Some(p) = port.filter(|p| in_use(*p)) {
                    return Err(format!(
                        "{}: Another program is using SSH port {p}, which the VM in saved state needs.",
                        node.name
                    ));
                }
                env.ui.info("Resuming from saved state");
                env.vbox.start_saved(&info)?;
                if let Some(p) = port {
                    taken.insert(p);
                    wait(env, &info.uuid, p)?;
                    if let Ok(mut r) = (env.connect)(p) {
                        guest::after_resume(&mut *r, node.ip, (env.now)());
                    }
                }
                (port, false)
            }
            // 일시 정지
            (None, None, _) => {
                env.ui.info("Resuming paused VM");
                env.vbox.resume(&info.uuid)?;
                (None, false)
            }
        };
        let configure = configure && (node.hostname.is_some() || node.ip.is_some());
        let mut remote = None;
        if configure || provision_now {
            let port = port.ok_or_else(|| {
                format!(
                    "{}: The VM has no SSH port forwarding rule (ssh).",
                    node.name
                )
            })?;
            let mut r = (env.connect)(port)?;
            if configure {
                configure_guest(env, &mut *r, node)?;
            }
            remote = Some(r);
        }
        if was_early {
            if let Some(s) = state.nodes.get_mut(&node.name) {
                s.early = false;
            }
            state.save(dir)?;
        }
        if let Some(b) = todo.boot {
            env.ui.done(b);
        }
        if let (true, Some(r)) = (provision_now, &mut remote) {
            run_provision(dir, &mut state, node, &mut **r, &*env.ui, &todo.provision)?;
        }
        if opts.no_provision && provision == Provision::None {
            env.ui.note(&format!(
                "==> {}: Skipping provisioning (--no-provision)",
                node.name
            ));
        }
        // 기다리는 동안 먼저 사용할 수 있으면 알린다(컨트롤 플레인이 끝나고 워커가 남았을 때). 이번에 프로비저닝한 노드만
        // 알린다. 다시 켤 때는 부팅 직후라 API 서버가 아직 뜨는 중이기 때문이다
        let left = todos[k + 1..]
            .iter()
            .any(|t| t.boot.is_some() || !t.provision.is_empty());
        if let (true, true, Some(n)) = (left, provision_now, &node.view.0.note) {
            for l in note_lines(n, dir) {
                env.ui.note(&l);
            }
        }
        // 이 노드를 마쳤다. 미리 켠 VM은 다음 차례에 사용한다
        guard.uuid = None;
    }
    if busy {
        let ssh = first.map(|n| format!("Connect: k8slab ssh {n}"));
        env.ui.finish(&node_count(count), &Vec::from_iter(ssh));
    }
    if !hot_added.is_empty() {
        env.ui.note(&reboot_notice(&hot_added));
    }
    Ok(())
}

/// `[[node]]`의 `note`를 화면 줄로 만든다. 끝의 `==> Note`(`reboot_notice`)와 같은 모양이다: 앞뒤와 제목 뒤에 빈 줄, 첫 줄은
/// `==>` 제목, 들여 쓰지 않은 줄은 설명(4칸), 들여 쓴 줄은 실행할 명령(6칸, 앞에 빈 줄). 다른 터미널은 보통 홈 폴더에서 열리므로
/// 첫 명령 앞에 실습 폴더로 가는 `cd`를 넣는다. 경로에 공백이 있으면 따옴표로 감싼다
fn note_lines(note: &str, dir: &Path) -> Vec<String> {
    let mut lines = note.lines().skip_while(|l| l.trim().is_empty());
    let Some(first) = lines.next() else {
        return Vec::new();
    };
    let d = std::path::absolute(dir)
        .unwrap_or_else(|_| dir.to_path_buf())
        .display()
        .to_string();
    let d = match d.contains(char::is_whitespace) {
        true => format!("\"{d}\""),
        false => d,
    };
    let mut out = vec![
        String::new(),
        format!("==> {}", first.trim()),
        String::new(),
    ];
    let mut commands = false;
    for l in lines {
        if l.trim().is_empty() {
            if out.last().is_some_and(|x| !x.is_empty()) {
                out.push(String::new());
            }
        } else if l.starts_with(char::is_whitespace) {
            if !commands {
                commands = true;
                if out.last().is_some_and(|x| !x.is_empty()) {
                    out.push(String::new());
                }
                out.push(format!("      cd {d}"));
            }
            out.push(format!("      {}", l.trim()));
        } else {
            out.push(format!("    {}", l.trim_end()));
        }
    }
    if out.last().is_some_and(|x| !x.is_empty()) {
        out.push(String::new());
    }
    out
}

/// Windows 하이퍼바이저가 켜진 PC에서 CPU를 부팅 뒤에 꽂은 VM은 게스트가 스스로 재부팅하면 CPU가 모두 꽂힌 채 부팅해 멈추거나
/// VM 프로세스가 끝난다(`docs/up.md`). 실습을 시작하기 직전에 보이도록 `up` 끝에 Homebrew의 Caveats처럼 따로 알리고, 실행할
/// 명령은 들여쓴 줄로 보여 준다
fn reboot_notice(nodes: &[&str]) -> String {
    let names = nodes.join(" ");
    [
        String::new(),
        "==> Note".into(),
        String::new(),
        format!(
            "    The hypervisor is on, so k8slab added CPUs to {} after booting.",
            nodes.join(", ")
        ),
        "    If you run reboot inside the VM, it may hang while booting or power off.".into(),
        "    To restart the VM, run these commands instead of reboot.".into(),
        String::new(),
        format!("      k8slab halt {names}"),
        format!("      k8slab up {names}"),
    ]
    .join("\n")
}

/// 프로비저닝 파일이 모두 있는지 VM을 건드리기 전에 확인한다. 베이그런트도 설정 검사(ConfigValidate)에서 셸 스크립트와
/// 복사할 파일이 있는지 본다. 프로비저닝 도중에 파일이 없다는 것을 알면 상태가 "시작함"으로 남아 다시 할 수 없다
fn check_sources(dir: &Path, nodes: &[&Node]) -> Result<(), String> {
    for node in nodes {
        for p in &node.provision {
            let (what, path) = match p {
                lab::Provision::Script { path, .. } => ("script", path),
                lab::Provision::Copy { source, .. } => ("file to copy", source),
                lab::Provision::Inline { .. } => continue,
            };
            let full = dir.join(path);
            if full.is_dir() {
                return Err(format!(
                    "{}: The {what} is a folder (copying folders is not supported): {}",
                    node.name,
                    full.display()
                ));
            }
            if !full.is_file() {
                return Err(format!(
                    "{}: The {what} does not exist: {}",
                    node.name,
                    full.display()
                ));
            }
        }
    }
    Ok(())
}

/// 부팅할 때마다 하는 게스트 설정. 베이그런트처럼 호스트 이름을 먼저, 고정 IP를 다음에 한다
/// (`action_boot`에서 SetHostname이 Network보다 안쪽에 있어 먼저 끝난다)
fn configure_guest<R: Runner>(env: &Env<R>, r: &mut dyn Remote, node: &Node) -> Result<(), String> {
    if let Some(h) = &node.hostname {
        if guest::change_host_name(r, h)? {
            env.ui.info(&format!("Changed hostname to {h}"));
        }
    }
    if let Some(ip) = node.ip {
        env.ui.info(&format!("Setting static IP (eth1 {ip}/24)"));
        guest::configure_network(r, ip, (env.now)())?;
    }
    Ok(())
}

/// 프로비저닝을 적힌 순서대로 1번 한다. 시작하기 전에 상태를 "시작함"으로 적어 실패해도 다시 하지 않는다(베이그런트의
/// sentinel과 같다)
fn run_provision(
    dir: &Path,
    state: &mut State,
    node: &Node,
    r: &mut dyn Remote,
    ui: &dyn Ui,
    steps: &[usize],
) -> Result<(), String> {
    let set = |state: &mut State, p: Provision| -> Result<(), String> {
        if let Some(s) = state.nodes.get_mut(&node.name) {
            s.provision = p;
        }
        state.save(dir)
    };
    set(state, Provision::Started)?;
    let read = |p: &str| {
        let path = dir.join(p);
        std::fs::read(&path).map_err(|e| format!("failed to read {}: {e}", path.display()))
    };
    for (p, step) in node.provision.iter().zip(steps) {
        ui.start(*step);
        let mut printer = guest::LinePrinter::new(|l| ui.output(l));
        let (what, code) = match p {
            lab::Provision::Script { path, args, env } => {
                let script = read(path)?;
                let code = guest::run_shell(r, &script, args, env, &mut |s, d| printer.feed(s, d))?;
                (path.clone(), code)
            }
            lab::Provision::Inline { command } => {
                let code = guest::run_shell(
                    r,
                    command.as_bytes(),
                    &[],
                    &Default::default(),
                    &mut |s, d| printer.feed(s, d),
                )?;
                ("inline script".to_string(), code)
            }
            lab::Provision::Copy { source, to } => {
                let path = dir.join(source);
                let meta = std::fs::metadata(&path)
                    .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
                guest::copy(r, &read(source)?, guest::local_mode(&meta), source, to)?;
                (source.clone(), 0)
            }
        };
        printer.flush();
        drop(printer);
        if code != 0 {
            return Err(format!(
                "{}: Provisioning ({what}) failed with exit code {code}. \
                 Like Vagrant, the next `k8slab up` does not run it again. To retry, run `k8slab destroy` to delete the VM, then run `k8slab up`.",
                node.name
            ));
        }
        ui.done(*step);
    }
    set(state, Provision::Done)
}

/// 노드의 VM을 찾는다(`docs/up.md`의 "노드 상태"). 없으면 None(새로 만든다). `redo`이면 지난번 프로비저닝을 끝내지
/// 못한 VM(Ctrl-C로 멈췄거나 스크립트가 실패했다)은 지우고 None을 돌려준다. 어디까지 했는지 알 수 없어 처음부터 다시 한다
fn find_vm<R: Runner>(
    env: &Env<R>,
    dir: &Path,
    state: &mut State,
    node: &Node,
    vm_name: &str,
    redo: bool,
) -> Result<Option<VmInfo>, String> {
    if let Some(s) = state.nodes.get(&node.name).cloned() {
        if !s.uuid.is_empty() {
            match env.vbox.info(&s.uuid)? {
                Some(info) if redo && s.provision == Provision::Started => {
                    env.ui.note(&format!(
                        "==> {}: Provisioning did not finish last time, recreating the VM",
                        node.name
                    ));
                    remove_vm(env, &info)?;
                }
                Some(info) => return Ok(Some(info)),
                // 등록하기 전에 중단됐으면 파일만 남아 있다
                None if discard_unregistered(env, &s.vm, &s.uuid) => {}
                None => env.ui.note(&format!(
                    "==> {}: Recorded VM no longer exists (deleted outside k8slab), creating it again",
                    node.name
                )),
            }
        } else if let Some(info) = env.vbox.info(&s.vm)? {
            // 복제한 뒤 UUID를 적기 전에 중단된 경우: 그 VM을 이어받는다
            state.nodes.insert(
                node.name.clone(),
                NodeState {
                    uuid: info.uuid.clone(),
                    ..s
                },
            );
            state.save(dir)?;
            return Ok(Some(info));
        }
        state.nodes.remove(&node.name);
        state.save(dir)?;
    }
    if env.vbox.info(vm_name)?.is_some() {
        return Err(format!(
            "VirtualBox already has a VM named {vm_name}. Another lab folder or Vagrant created it. \
             If Vagrant created it, run `vagrant destroy` in that folder, then try again."
        ));
    }
    Ok(None)
}

/// VM을 끄고 디스크와 함께 지운다
fn remove_vm<R: Runner>(env: &Env<R>, info: &VmInfo) -> Result<(), String> {
    match info.state {
        VmState::PowerOff | VmState::Aborted => {}
        VmState::Saved => env.vbox.discard_state(&info.uuid)?,
        _ => env.vbox.poweroff(&info.uuid)?,
    }
    env.vbox.delete(&info.uuid)
}

/// 기본 VM을 연결 복제해 등록한다. 복제본은 기본 VM의 그룹과 숨김 값을 물려받는다. 열려 있는 관리자 창은 VM이 등록될 때의 두 값을
/// 계속 사용하므로(나중에 `modifyvm`, `setextradata`로 바꿔도 창을 다시 열 때까지 그대로다) 등록하기 전에 설정 파일을 고친다.
/// `clonevm --groups`는 반영되지 않는다. 고치지 못하면 그대로 등록하고 숨김 값만 지운다. 그룹은 부팅 전에 `prepare`가 바꾼다
fn clone_vm<R: Runner>(
    env: &Env<R>,
    base: &str,
    vm_name: &str,
    uuid: &str,
    group: Option<&str>,
) -> Result<(), String> {
    if let Some((root, cfg)) = clone_paths(env, vm_name) {
        env.vbox
            .clone_linked(base, "base", vm_name, uuid, CloneTo::Folder(&root))?;
        let xml = std::fs::read_to_string(&cfg)
            .map_err(|e| format!("failed to read {}: {e}", cfg.display()))?;
        let file = cfg.to_string_lossy();
        if let Some(edited) = vbox::edit_clone_settings(&xml, group, HIDE_FROM_MANAGER) {
            if std::fs::write(&cfg, edited).is_ok() && env.vbox.register(&file).is_ok() {
                return Ok(());
            }
            std::fs::write(&cfg, &xml)
                .map_err(|e| format!("failed to write {}: {e}", cfg.display()))?;
        }
        env.vbox.register(&file)?;
    } else {
        env.vbox
            .clone_linked(base, "base", vm_name, uuid, CloneTo::Registered)?;
    }
    show_in_manager(env, uuid);
    Ok(())
}

/// 꺼진 VM에 연결된 디스크가 없으면 이유와 할 일을 알린다. 그대로 시작하면 부팅되지 않아 SSH를 5분 동안 기다리다 끝난다.
///
/// 실행 중 저장이 실패한 VM을 끄지 않고 다시 저장하면(0.3.6까지의 k8slab, VirtualBox 관리자) 이렇게 된다
/// ([`crate::manage::snapshot_save`]). 접근할 수 없는 VM(inaccessible)도 디스크가 보이지 않으므로 상태를 정해 본다
pub(crate) fn check_disk(node: &Node, info: &VmInfo) -> Result<(), String> {
    let off = matches!(
        info.state,
        VmState::PowerOff | VmState::Aborted | VmState::Saved
    );
    if off && info.disks.is_empty() {
        return Err(format!(
            "{}: This VM has no disk, so it cannot boot. This happens when a snapshot of a running VM fails and \
             another one is saved before the VM is halted. Restore an earlier snapshot, or recreate the lab with \
             `k8slab destroy -f` and `k8slab up`.",
            node.name
        ));
    }
    Ok(())
}

/// 복제본을 둘 VirtualBox의 VM 폴더와 그 설정 파일. VirtualBox가 파일 이름에서 바꿀 수 있는 글자가 VM 이름에 있으면 위치를 알 수
/// 없으므로 None이다
fn clone_paths<R: Runner>(env: &Env<R>, vm_name: &str) -> Option<(PathBuf, PathBuf)> {
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_.() ".contains(c);
    if !vm_name.chars().all(plain) || vm_name.starts_with('.') || vm_name.ends_with(['.', ' ']) {
        return None;
    }
    let root = env.vbox.machine_folder().ok().flatten()?;
    let cfg = root.join(vm_name).join(format!("{vm_name}.vbox"));
    Some((root, cfg))
}

/// 복제하고 등록하기 전에 중단된 VM의 파일을 지운다. 남아 있으면 같은 이름으로 다시 복제하지 못한다. 설정 파일의 UUID가 k8slab이
/// 정한 것이고 한 번도 켜지 않았을 때만 지운다(켠 VM에는 `Logs` 폴더가 있다). 지웠으면 true
fn discard_unregistered<R: Runner>(env: &Env<R>, vm_name: &str, uuid: &str) -> bool {
    let Some((root, cfg)) = clone_paths(env, vm_name) else {
        return false;
    };
    let dir = root.join(vm_name);
    let ours = !uuid.is_empty()
        && std::fs::read_to_string(&cfg).is_ok_and(|x| x.contains(&format!("uuid=\"{{{uuid}}}\"")));
    ours && !dir.join("Logs").exists()
        && matches!(env.vbox.info(uuid), Ok(None))
        && std::fs::remove_dir_all(&dir).is_ok()
}

/// 실습 VM에 숨김 값이 있으면 지운다. 0.3.1은 기본 VM의 값이 실습 VM에도 들어가 관리자 창에 보이지 않았다. 지웠으면 true. 화면
/// 표시일 뿐이라 실패해도 계속한다
fn show_in_manager<R: Runner>(env: &Env<R>, vm: &str) -> bool {
    matches!(env.vbox.extradata(vm, HIDE_FROM_MANAGER), Ok(Some(v)) if v == "true")
        && env.vbox.clear_extradata(vm, HIDE_FROM_MANAGER).is_ok()
}

/// 기본 VM에서 연결 복제하고 NIC1 MAC을 box 값으로 맞춘다(베이그런트 `action/match_mac_address.rb`, VM을 만들 때 1번)
fn create<R: Runner>(
    env: &Env<R>,
    dir: &Path,
    state: &mut State,
    node: &Node,
    vm_name: &str,
    group: Option<&str>,
    (base, b): (&str, &BoxDir),
) -> Result<VmInfo, String> {
    env.ui
        .info(&format!("Creating VM {vm_name} (linked clone)"));
    // UUID를 정해 복제 직전에 기록하고 그 UUID로 복제한다. 복제 뒤 중단돼도 다음 실행에서 이 VM을 찾는다. 다른 폴더가
    // 같은 이름으로 만든 VM은 UUID가 달라 건드리지 않는다
    let uuid = (env.new_uuid)(vm_name);
    state.nodes.insert(
        node.name.clone(),
        NodeState {
            vm: vm_name.to_string(),
            uuid: uuid.clone(),
            provision: Provision::None,
            early: false,
        },
    );
    state.save(dir)?;
    if let Err(e) = clone_vm(env, base, vm_name, &uuid, group) {
        let _ = env.vbox.delete(&uuid);
        discard_unregistered(env, vm_name, &uuid);
        state.nodes.remove(&node.name);
        state.save(dir)?;
        return Err(e);
    }
    let info = env
        .vbox
        .info(&uuid)?
        .ok_or_else(|| format!("Could not find the VM just created: {vm_name}"))?;
    if let Some(mac) = &b.base_mac {
        env.vbox
            .modify(&info.uuid, &["--macaddress1".into(), mac.clone()])?;
    }
    Ok(info)
}

pub fn ssh_port_of(info: &VmInfo) -> Option<u16> {
    info.forwards
        .iter()
        .find(|f| f.name == "ssh")
        .map(|f| f.host_port)
}

/// SSH 로그인을 기다린다. 기다리는 동안 VM이 꺼지면 바로 멈춘다. Windows 하이퍼바이저가 켜져 있으면 실패에 그 안내를 붙인다
pub fn wait<R: Runner>(env: &Env<R>, uuid: &str, port: u16) -> Result<(), String> {
    // 확실히 꺼졌을 때만 멈춘다. VM이 바쁠 때 showvminfo가 잠깐 실패하는데("The object is not ready", E_ACCESSDENIED)
    // 이를 꺼짐으로 보면 부팅 중인 VM을 두고 멈춘다(Windows 하이퍼바이저가 켜진 PC에서 워커 부팅 22초 만에 1번). 실패하면
    // 다음 확인에서 다시 묻는다
    // 멈출 때 오류에 읽은 상태를 붙여 원인을 알 수 있게 한다
    let seen = std::cell::RefCell::new(String::new());
    let alive = || match env.vbox.info(uuid) {
        Ok(Some(i)) => {
            *seen.borrow_mut() = i.state.as_str().to_string();
            !matches!(
                i.state.as_str(),
                "poweroff" | "aborted" | "saved" | "gurumeditation"
            )
        }
        Ok(None) => {
            *seen.borrow_mut() = "not created".into();
            false
        }
        Err(_) => true,
    };
    (env.wait_ssh)(port, SSH_LIMIT, &alive).map_err(|e| {
        let e = match seen.borrow().as_str() {
            s @ ("poweroff" | "aborted" | "saved" | "gurumeditation" | "not created") => {
                format!("{e} (VM state: {s})")
            }
            _ => e,
        };
        if env.hypervisor {
            format!("{e}\n{HYPERVISOR_HINT}")
        } else {
            e
        }
    })
}

/// [`prepare`]한 VM을 켜고 SSH 로그인을 기다린다
fn start_and_wait<R: Runner>(
    env: &Env<R>,
    node: &Node,
    info: &VmInfo,
    port: u16,
) -> Result<(), String> {
    let cpus = node.cpus.or(info.cpus).unwrap_or(1);
    let one_cpu_boot = env.hypervisor && cpus > 1;
    if one_cpu_boot {
        env.ui.info(&format!(
            "Booting (SSH 127.0.0.1:{port}, with 1 CPU, then adding CPUs up to {cpus})"
        ));
    } else {
        env.ui.info(&format!("Booting (SSH 127.0.0.1:{port})"));
    }
    env.vbox.start(&info.uuid)?;
    wait(env, &info.uuid, port)?;
    if one_cpu_boot {
        hot_add_cpus(env, &info.uuid, port, cpus)
            .map_err(|e| format!("{}: Could not add CPUs up to {cpus}: {e}", node.name))?;
    }
    Ok(())
}

/// 미리 켠 다음 노드의 VM. 지금 노드에서 오류로 멈추면 끈다. 게스트 설정 전이므로 다음 `up`이 부팅하며 설정한다
struct Early<'a, R: Runner> {
    vbox: &'a Vbox<R>,
    uuid: Option<String>,
}

impl<R: Runner> Drop for Early<'_, R> {
    fn drop(&mut self) {
        if let Some(u) = &self.uuid {
            let _ = self.vbox.poweroff(u);
        }
    }
}

/// 부팅하기 전에 VM 설정을 다시 적용하고 SSH 포트 규칙을 만든다. 사용할 SSH 포트를 돌려준다
fn prepare<R: Runner>(
    env: &Env<R>,
    lab: &Lab,
    node: &Node,
    nets: &BTreeMap<[u8; 3], String>,
    info: &VmInfo,
    in_use: &dyn Fn(u16) -> bool,
) -> Result<u16, String> {
    let settings = boot_settings(lab, node, nets, env.host_only_net);
    env.vbox.modify(&info.uuid, &settings)?;
    let cpus = node.cpus.or(info.cpus).unwrap_or(1);
    let one_cpu_boot = env.hypervisor && cpus > 1;
    if one_cpu_boot {
        // CPU 0번만 꽂고 부팅한다(아래 hot_add_cpus). 이미 빠진 CPU를 빼면 오류가 나므로 하나씩 빼고 오류는 넘어간다
        env.vbox
            .modify(&info.uuid, &["--cpu-hotplug".into(), "on".into()])?;
        for i in 1..cpus {
            let _ = env
                .vbox
                .modify(&info.uuid, &["--unplug-cpu".into(), i.to_string()]);
        }
    } else if cpus > 1 && vbox::cpu_hotplug(info) {
        // 하이퍼바이저를 끈 뒤: 빠진 CPU를 다시 꽂고 핫플러그를 끈다(모든 CPU가 꽂혀 있어야 끌 수 있다)
        for i in 1..cpus {
            let _ = env
                .vbox
                .modify(&info.uuid, &["--plug-cpu".into(), i.to_string()]);
        }
        env.vbox
            .modify(&info.uuid, &["--cpu-hotplug".into(), "off".into()])?;
    }
    // 베이그런트의 sane_defaults처럼 따로 실행하고 실패해도 넘어간다(VirtualBox 버전에 따라 받지 않는 옵션일 수 있다)
    for opt in [["--rtcuseutc", "on"], ["--natdnsproxy1", "on"]] {
        let _ = env.vbox.modify(&info.uuid, &opt.map(String::from));
    }
    // NIC1의 규칙을 모두 지운다. amd64 box에는 ssh(2222) 규칙이 이미 들어 있다
    for f in &info.forwards {
        env.vbox.modify(
            &info.uuid,
            &["--natpf1".into(), "delete".into(), f.name.clone()],
        )?;
    }
    let (port, changed) = choose_port(node.ssh_port, in_use)?;
    if changed {
        env.ui.note(&format!(
            "Note: Another program is using SSH port {old} for {node}, so k8slab uses {port} instead.",
            old = node.ssh_port.unwrap_or(2222),
            node = node.name
        ));
    }
    // 포트를 지정하지 않은 노드는 베이그런트처럼 127.0.0.1에만 연다
    let host_ip = if node.ssh_port.is_some() {
        ""
    } else {
        "127.0.0.1"
    };
    env.vbox.modify(
        &info.uuid,
        &["--natpf1".into(), format!("ssh,tcp,{host_ip},{port},,22")],
    )?;
    Ok(port)
}

/// 다음 노드의 VM을 지금 만들어 켜 두고 SSH는 기다리지 않는다. 지금 노드를 기다리고 프로비저닝하는 동안 부팅이 끝난다.
/// 게스트 설정(호스트 이름, 고정 IP)은 그 노드 차례에 한다. 그 전에 `up`이 멈추면 다음 `up`이 설정부터 하도록 상태에 표시한다
#[allow(clippy::too_many_arguments)]
fn start_early<R: Runner>(
    env: &Env<R>,
    dir: &Path,
    state: &mut State,
    lab: &Lab,
    nets: &BTreeMap<[u8; 3], String>,
    base: Option<&(String, BoxDir)>,
    node: &Node,
    vm_name: &str,
    info: Option<VmInfo>,
    in_use: &dyn Fn(u16) -> bool,
) -> Result<(VmInfo, u16), String> {
    let info = match info {
        Some(i) => i,
        None => {
            let (base_vm, b) = base.expect("the base VM is ready when there are nodes to create");
            create(
                env,
                dir,
                state,
                node,
                vm_name,
                lab.group.as_deref(),
                (base_vm, b),
            )?
        }
    };
    let port = prepare(env, lab, node, nets, &info, in_use)?;
    env.ui.info(&format!(
        "Starting {} now so that it boots in the meantime (SSH 127.0.0.1:{port})",
        node.name
    ));
    if let Some(s) = state.nodes.get_mut(&node.name) {
        s.early = true;
    }
    state.save(dir)?;
    env.vbox.start(&info.uuid)?;
    Ok((info, port))
}

/// Windows 하이퍼바이저가 켜져 있으면 VirtualBox 7.2가 APIC를 직접 흉내 내는데 이때 CPU 사이 인터럽트(IPI)가 제때 전달되지
/// 않아 CPU가 여러 개인 VM이 부팅(initramfs)에서 멈출 수 있다. 그래서 CPU 1개로 부팅하고 SSH가 되면 나머지 CPU를 꽂아
/// 켠다. `kubeadm`은 컨트롤 플레인에 CPU 2개를 요구하므로 프로비저닝 전에 늘린다
fn hot_add_cpus<R: Runner>(env: &Env<R>, uuid: &str, port: u16, cpus: u32) -> Result<(), String> {
    for i in 1..cpus {
        env.vbox.plug_cpu(uuid, i)?;
    }
    guest::online_cpus(&mut *(env.connect)(port)?, cpus)
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::testutil::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn configures_guest_then_provisions_once_in_order() {
        let (roots, dir) = setup_prov("prov");
        let fake = Fake::default();
        let log = GuestLog::default();
        let (e, _) = env_with(&fake, roots, &[], true, &log);
        let lab = lab::parse(PROV_LAB).unwrap();
        up(&e, &dir, &lab, &Options::default()).unwrap();

        let sent: Vec<(u16, String)> = log.sent.borrow().clone();
        let pos = |port: u16, needle: &str| {
            sent.iter()
                .position(|(p, t)| *p == port && t.contains(needle))
                .unwrap_or_else(|| panic!("{port}에 보내지 않았습니다: {needle}"))
        };
        // 컨트롤 플레인: 호스트 이름, 고정 IP, script, inline, copy 순서. 그다음 워커
        let order = [
            pos(60010, "hostnamectl set-hostname 'cp-k8s'"),
            pos(60010, "- 192.168.1.10/24"),
            pos(60010, "'/tmp/vagrant-shell'; fi\necho a\n"),
            pos(
                60010,
                "PATH=\"$PATH:/usr/local/bin\" /tmp/vagrant-shell \"1.35.0\"",
            ),
            pos(60010, "'/tmp/vagrant-shell'; fi\necho inline"),
            pos(60010, "'c.txt'; fi\nraw\r\n"),
            pos(60101, "hostnamectl set-hostname 'w1-k8s'"),
            pos(60101, "'/tmp/vagrant-shell'; fi\necho w\n"),
        ];
        assert!(order.windows(2).all(|w| w[0] < w[1]), "{order:?}");
        assert_eq!(provision_of(&dir, "cp"), Provision::Done);
        assert!(log.printed.borrow().iter().any(|l| l == "    cp: ok"));

        // 끈 뒤 다시 up: 게스트 설정은 다시 하고 프로비저닝은 하지 않는다
        fake.set_state("cp(prov)", "poweroff");
        log.clear();
        up(&e, &dir, &lab, &Options::default()).unwrap();
        assert_eq!(log.count("hostnamectl"), 1);
        assert_eq!(log.count("netplan apply"), 1);
        assert_eq!(log.count("/tmp/vagrant-shell"), 0);
    }

    /// 진행 화면: 할 일을 먼저 알리고 단계마다 시작과 끝을 알린다. 첫 노드가 끝나면 남은 노드가 있을 때만 안내한다
    #[test]
    fn tells_steps_in_order_and_what_can_be_used_early() {
        let (roots, dir) = setup("steps");
        for f in ["a.sh", "b.sh"] {
            std::fs::write(dir.join(f), "echo").unwrap();
        }
        let src = r#"
[lab]
box = "sysnet4admin/Ubuntu-k8s"
title = "시험 실습"
[[node]]
name = "cp"
hostname = "cp"
provision = [{ script = "a.sh", title = "준비", secs = 7 }, { script = "b.sh" }]
note = """
들어가 볼 수 있습니다
  k8slab ssh cp"""
[[node]]
name = "w1"
provision = [{ script = "a.sh" }]
"#;
        let lab = lab::parse(src).unwrap();
        let fake = Fake::default();
        let log = GuestLog::default();
        let (e, _) = env_with(&fake, roots, &[], true, &log);
        up(&e, &dir, &lab, &Options::default()).unwrap();
        let p = log.printed.borrow();
        let steps: Vec<&str> = p
            .iter()
            .map(String::as_str)
            .filter(|l| {
                l.starts_with(['>', '<'])
                    || l.starts_with("plan")
                    || l.starts_with("finish")
                    || l.contains("들어가 볼")
                    || l.contains("k8slab ssh cp")
                    || l.trim_start().starts_with("cd ")
                    || l.is_empty()
            })
            .collect();
        // 안내는 앞뒤와 제목 뒤에 빈 줄을 두고, 첫 줄은 `==>`, 명령 앞에 실습 폴더로 가는 `cd`가 들어간다
        let cd = format!("      cd {}", dir.display());
        assert_eq!(
            steps,
            [
                "plan 시험 실습, 2 nodes",
                "> : Prepare base VM",
                "< : Prepare base VM",
                "> cp: Create and boot VM",
                "< cp: Create and boot VM",
                "> cp: 준비",
                "< cp: 준비",
                "> cp: b.sh",
                "< cp: b.sh",
                "",
                "==> 들어가 볼 수 있습니다",
                "",
                cd.as_str(),
                "      k8slab ssh cp",
                "",
                "> w1: Create and boot VM",
                "< w1: Create and boot VM",
                "> w1: a.sh",
                "< w1: a.sh",
                "finish 2 nodes Connect: k8slab ssh cp",
            ]
        );
        drop(p);
        log.printed.borrow_mut().clear();
        // 모두 실행 중이고 프로비저닝도 끝났으면 할 일이 없으므로 화면도 없다
        up(&e, &dir, &lab, &Options::default()).unwrap();
        let p = log.printed.borrow();
        assert!(
            !p.iter()
                .any(|l| l.starts_with("plan") || l.starts_with("finish")),
            "{p:?}"
        );
        assert!(
            p.iter().any(|l| l == "==> cp: VM is already running"),
            "{p:?}"
        );
        drop(p);
        log.printed.borrow_mut().clear();
        // VM을 종료한 뒤 다시 실행하면 부팅만 한다. cp 부팅 직후에는 API 서버가 아직 뜨는 중이므로 안내를 보이지 않는다
        let vms: Vec<String> = fake.vms.borrow().keys().cloned().collect();
        for n in vms {
            fake.set_state(&n, "poweroff");
        }
        up(&e, &dir, &lab, &Options::default()).unwrap();
        let p = log.printed.borrow();
        assert!(p.iter().any(|l| l.starts_with("< cp: ")), "{p:?}");
        assert!(!p.iter().any(|l| l.contains("들어가 볼")), "{p:?}");
    }

    #[test]
    fn note_starts_with_an_arrow_and_tells_the_folder() {
        // 기본 실습의 안내 그대로
        let k8slabfile = include_str!("../labs/default/k8slabfile");
        let note = k8slabfile
            .split("note = \"\"\"")
            .nth(1)
            .and_then(|s| s.split("\"\"\"").next())
            .expect("the default lab has a note");
        // 절대 경로의 모양은 운영체제마다 다르다(Windows는 드라이브 문자가 붙는다)
        let shown = |p: &str| std::path::absolute(p).unwrap().display().to_string();
        let lines = note_lines(note, Path::new("/home/u/k8slab-default"));
        let cd = format!("      cd {}", shown("/home/u/k8slab-default"));
        assert_eq!(
            lines,
            [
                "",
                "==> You can start using the cluster now",
                "",
                "    The control plane is ready. The workers keep joining in the",
                "    background. Open another terminal and run:",
                "",
                cd.as_str(),
                "      k8slab ssh cp-k8s",
                "      sudo kubectl get nodes",
                "",
            ]
        );
        // 80칸 안에 들어간다(경로 줄은 실습 폴더에 따라 다르다)
        assert!(lines
            .iter()
            .filter(|l| !l.contains(" cd "))
            .all(|l| l.chars().count() <= 80));
        // 공백이 있는 경로는 따옴표로 감싼다. 첫 줄 앞의 빈 줄은 건너뛴다. 설명이 없어도 명령 앞에는 빈 줄을 둔다
        let lines = note_lines("\nready\n  k8slab ssh cp", Path::new("/home/a b/lab"));
        let cd = format!("      cd \"{}\"", shown("/home/a b/lab"));
        assert_eq!(
            lines,
            ["", "==> ready", "", cd.as_str(), "      k8slab ssh cp", ""]
        );
        // 명령이 없으면 `cd`도 넣지 않는다
        let lines = note_lines("Heads up\nThe workers are slow.", Path::new("/lab"));
        assert_eq!(
            lines,
            ["", "==> Heads up", "", "    The workers are slow.", ""]
        );
    }

    #[test]
    fn failed_provision_stops_and_recreates_the_vm_next_time() {
        let (roots, dir) = setup_prov("provfail");
        let fake = Fake::default();
        let log = GuestLog::default();
        *log.fail.borrow_mut() = Some("/tmp/vagrant-shell \"1.35.0\"");
        let (e, _) = env_with(&fake, roots, &[], true, &log);
        let lab = lab::parse(PROV_LAB).unwrap();
        let err = up(&e, &dir, &lab, &Options::default()).unwrap_err();
        assert!(err.contains("a.sh") && err.contains("exit code 2"), "{err}");
        assert_eq!(provision_of(&dir, "cp"), Provision::Started);
        // 워커는 컨트롤 플레인을 프로비저닝하는 동안 미리 켰다가 끈다. 프로비저닝과 게스트 설정은 하지 않는다
        assert!(fake.has("--name w1(prov)"));
        assert!(fake.has("controlvm uuid-w1(prov) poweroff"));
        assert_eq!(fake.vms.borrow()["w1(prov)"].state, "poweroff");
        assert!(State::load(&dir).unwrap().nodes["w1"].early);
        assert_eq!(
            log.sent
                .borrow()
                .iter()
                .filter(|(p, _)| *p == 60101)
                .count(),
            0
        );
        assert!(log.printed.borrow().iter().any(|l| l == "    cp: boom"));
        // 실패한 단계라고 화면에 남긴다
        assert_eq!(log.printed.borrow().last().unwrap(), "fail");

        // 다시 up: 프로비저닝을 끝내지 못한 컨트롤 플레인은 어디까지 했는지 알 수 없으므로 VM을 지우고 처음부터 한다
        *log.fail.borrow_mut() = None;
        log.clear();
        up(&e, &dir, &lab, &Options::default()).unwrap();
        assert!(log
            .printed
            .borrow()
            .iter()
            .any(|l| l == "==> cp: Provisioning did not finish last time, recreating the VM"));
        let pos = |s: &str| {
            fake.log
                .borrow()
                .iter()
                .rposition(|l| l.contains(s))
                .unwrap()
        };
        assert!(
            pos("controlvm uuid-cp(prov) poweroff") < pos("unregistervm uuid-cp(prov) --delete")
        );
        assert!(pos("unregistervm uuid-cp(prov) --delete") < pos("--name cp(prov)"));
        assert!(
            log.sent
                .borrow()
                .iter()
                .filter(|(p, _)| *p == 60010)
                .count()
                > 0
        );
        assert_eq!(provision_of(&dir, "cp"), Provision::Done);
        assert_eq!(provision_of(&dir, "w1"), Provision::Done);
        // 꺼 둔 워커는 다시 부팅하며 게스트 설정을 하고 표시를 지운다
        assert_eq!(log.count("hostnamectl set-hostname 'w1-k8s'"), 1);
        assert!(!State::load(&dir).unwrap().nodes["w1"].early);
    }

    #[test]
    fn warns_about_nodes_provisioned_before_a_recreated_one() {
        let (roots, dir) = setup_prov("provwarn");
        let fake = Fake::default();
        let log = GuestLog::default();
        *log.fail.borrow_mut() = Some("/tmp/vagrant-shell \"1.35.0\"");
        let (e, _) = env_with(&fake, roots, &[], true, &log);
        let lab = lab::parse(PROV_LAB).unwrap();
        up(&e, &dir, &lab, &Options::default()).unwrap_err();
        // 워커만 골라 올리면 컨트롤 플레인은 그대로 두고 워커를 프로비저닝한다
        *log.fail.borrow_mut() = None;
        let only_w1 = Options {
            names: vec!["w1".into()],
            ..Options::default()
        };
        up(&e, &dir, &lab, &only_w1).unwrap();
        assert_eq!(provision_of(&dir, "cp"), Provision::Started);
        assert_eq!(provision_of(&dir, "w1"), Provision::Done);
        // 컨트롤 플레인을 다시 만들면 그보다 먼저 설정한 워커를 알린다
        log.clear();
        up(&e, &dir, &lab, &Options::default()).unwrap();
        assert!(
            log.printed.borrow().iter().any(|l| l
                == "==> w1: Provisioned before cp was recreated. If it does not work, run \
                    `k8slab destroy -f w1`, then run `k8slab up` again."),
            "{:?}",
            log.printed.borrow()
        );
    }

    #[test]
    fn starts_the_next_vm_while_provisioning() {
        let (roots, dir) = setup_prov("early");
        let fake = Fake::default();
        let log = GuestLog::default();
        let (e, waited) = env_with(&fake, roots, &[], true, &log);
        let lab = lab::parse(PROV_LAB).unwrap();
        up(&e, &dir, &lab, &Options::default()).unwrap();
        // 워커의 VM은 컨트롤 플레인의 단계 안에서 켜고, 워커 차례에는 SSH만 기다린다
        let printed = log.printed.borrow().clone();
        let at = |s: &str| printed.iter().position(|l| l.contains(s)).unwrap();
        assert!(
            at("Starting w1 now") < at("< cp: Create and boot VM"),
            "{printed:?}"
        );
        assert!(at("Starting w1 now") < at("> cp: a.sh"), "{printed:?}");
        assert!(
            at("Waiting for SSH (127.0.0.1:60101)") > at("< cp: c.txt"),
            "{printed:?}"
        );
        assert_eq!(*waited.borrow(), [60010, 60101]);
        assert_eq!(
            fake.log
                .borrow()
                .iter()
                .filter(|l| l.contains("startvm"))
                .count(),
            2
        );
        // 워커도 게스트 설정과 프로비저닝을 하고 표시가 남지 않는다
        assert_eq!(log.count("hostnamectl set-hostname 'w1-k8s'"), 1);
        assert_eq!(provision_of(&dir, "w1"), Provision::Done);
        assert!(!State::load(&dir).unwrap().nodes["w1"].early);
    }

    #[test]
    fn restart_boots_the_next_vm_while_waiting() {
        let (roots, dir) = setup_prov("early-restart");
        let fake = Fake::default();
        let log = GuestLog::default();
        let (e, waited) = env_with(&fake, roots, &[], true, &log);
        let lab = lab::parse(PROV_LAB).unwrap();
        up(&e, &dir, &lab, &Options::default()).unwrap();
        // halt 뒤 up: 프로비저닝은 없고 부팅만 한다. 컨트롤 플레인을 기다리기 전에 워커를 켠다
        fake.set_state("cp(prov)", "poweroff");
        fake.set_state("w1(prov)", "poweroff");
        fake.log.borrow_mut().clear();
        log.printed.borrow_mut().clear();
        log.clear();
        waited.borrow_mut().clear();
        up(&e, &dir, &lab, &Options::default()).unwrap();
        let starts: Vec<String> = fake
            .log
            .borrow()
            .iter()
            .filter(|l| l.starts_with("startvm"))
            .cloned()
            .collect();
        assert_eq!(starts.len(), 2, "{starts:?}");
        assert!(starts[0].contains("w1(prov)"), "{starts:?}");
        assert_eq!(*waited.borrow(), [60010, 60101]);
        // 포트는 적힌 순서대로 정한다
        let printed = log.printed.borrow().clone();
        let at = |s: &str| printed.iter().position(|l| l.contains(s)).unwrap();
        assert!(
            at("Booting (SSH 127.0.0.1:60010)") > at("Starting w1 now"),
            "{printed:?}"
        );
        assert_eq!(
            log.count("/tmp/vagrant-shell"),
            0,
            "프로비저닝은 처음 1번만"
        );
    }

    #[test]
    fn powers_off_the_early_vm_when_this_node_fails() {
        let (roots, dir) = setup_prov("early-fail");
        let fake = Fake::default();
        let log = GuestLog::default();
        let (mut e, _) = env_with(&fake, roots, &[], true, &log);
        e.wait_ssh = Box::new(|p, _, _| {
            if p == 60010 {
                Err("timed out".into())
            } else {
                Ok(())
            }
        });
        let lab = lab::parse(PROV_LAB).unwrap();
        let err = up(&e, &dir, &lab, &Options::default()).unwrap_err();
        assert!(err.contains("timed out"), "{err}");
        assert_eq!(fake.vms.borrow()["w1(prov)"].state, "poweroff");
        assert!(fake.has("controlvm uuid-w1(prov) poweroff"));
        assert!(State::load(&dir).unwrap().nodes["w1"].early);
    }

    #[test]
    fn does_not_start_early_with_the_hypervisor_on() {
        let (roots, dir) = setup_prov("early-hv");
        let fake = Fake::default();
        let log = GuestLog::default();
        *log.fail.borrow_mut() = Some("/tmp/vagrant-shell \"1.35.0\"");
        let (mut e, _) = env_with(&fake, roots, &[], true, &log);
        e.hypervisor = true;
        let lab = lab::parse(PROV_LAB).unwrap();
        up(&e, &dir, &lab, &Options::default()).unwrap_err();
        assert!(!fake.has("--name w1(prov)"));
    }

    #[test]
    fn configures_a_vm_left_running_before_its_setup() {
        let (roots, dir) = setup_prov("early-left");
        let fake = Fake::default();
        let log = GuestLog::default();
        let (e, waited) = env_with(&fake, roots, &[], true, &log);
        let lab = lab::parse(PROV_LAB).unwrap();
        up(&e, &dir, &lab, &Options::default()).unwrap();
        // 워커를 미리 켠 뒤 게스트 설정 전에 up이 멈춘 상태(Ctrl-C 등)
        let mut st = State::load(&dir).unwrap();
        let w1 = st.nodes.get_mut("w1").unwrap();
        w1.early = true;
        w1.provision = Provision::None;
        st.save(&dir).unwrap();
        log.clear();
        waited.borrow_mut().clear();
        up(&e, &dir, &lab, &Options::default()).unwrap();
        // 실행 중이지만 설정부터 하고 프로비저닝한다
        assert_eq!(*waited.borrow(), [60101]);
        assert_eq!(log.count("hostnamectl set-hostname 'w1-k8s'"), 1);
        assert_eq!(provision_of(&dir, "w1"), Provision::Done);
        assert!(!State::load(&dir).unwrap().nodes["w1"].early);
        assert!(!log
            .printed
            .borrow()
            .iter()
            .any(|l| l.contains("w1: VM is already running")));
        // 설정은 w1의 단계 안에서 한다(노드 이름이 붙는다)
        let printed = log.printed.borrow().clone();
        let at = |s: &str| printed.iter().position(|l| l == s).unwrap();
        assert!(at("> w1: Boot VM") < at("< w1: Boot VM"), "{printed:?}");
    }

    #[test]
    fn no_provision_then_up_provisions_running_vm() {
        let (roots, dir) = setup_prov("noprov");
        let fake = Fake::default();
        let log = GuestLog::default();
        let (e, waited) = env_with(&fake, roots, &[], true, &log);
        let lab = lab::parse(PROV_LAB).unwrap();
        let opts = Options {
            names: vec![],
            no_provision: true,
        };
        up(&e, &dir, &lab, &opts).unwrap();
        assert_eq!(log.count("hostnamectl"), 2);
        assert_eq!(log.count("/tmp/vagrant-shell"), 0);
        assert_eq!(provision_of(&dir, "cp"), Provision::None);

        // 실행 중인 VM이지만 프로비저닝하지 않았으므로 SSH를 기다린 뒤 프로비저닝한다. 게스트 설정은 다시 하지 않는다
        log.clear();
        waited.borrow_mut().clear();
        up(&e, &dir, &lab, &Options::default()).unwrap();
        assert_eq!(*waited.borrow(), vec![60010, 60101]);
        assert_eq!(log.count("hostnamectl"), 0);
        assert_eq!(provision_of(&dir, "cp"), Provision::Done);
        assert_eq!(provision_of(&dir, "w1"), Provision::Done);
    }

    #[test]
    fn missing_provision_file_stops_before_any_vm() {
        let (roots, dir) = setup_prov("missing");
        std::fs::remove_file(dir.join("w.sh")).unwrap();
        let fake = Fake::default();
        let (e, _) = env(&fake, roots, &[], true);
        let err = up(
            &e,
            &dir,
            &lab::parse(PROV_LAB).unwrap(),
            &Options::default(),
        )
        .unwrap_err();
        assert!(err.contains("w1") && err.contains("w.sh"), "{err}");
        assert!(
            fake.log.borrow().is_empty(),
            "VBoxManage를 실행하지 않아야 합니다"
        );

        std::fs::create_dir(dir.join("w.sh")).unwrap();
        let err = up(
            &e,
            &dir,
            &lab::parse(PROV_LAB).unwrap(),
            &Options::default(),
        )
        .unwrap_err();
        assert!(err.contains("folder"), "{err}");
    }

    #[test]
    fn paused_vm_is_only_resumed() {
        let (roots, dir) = setup_prov("paused");
        let fake = Fake::default();
        let log = GuestLog::default();
        let (e, _) = env_with(&fake, roots, &[], true, &log);
        let lab = lab::parse(PROV_LAB).unwrap();
        let no = Options {
            names: vec!["cp".into()],
            no_provision: true,
        };
        up(&e, &dir, &lab, &no).unwrap();
        fake.set_state("cp(prov)", "paused");
        log.clear();
        up(&e, &dir, &lab, &only("cp")).unwrap();
        assert!(fake.has("controlvm uuid-cp(prov) resume"));
        assert!(log.sent.borrow().is_empty());
    }

    fn only(name: &str) -> Options {
        Options {
            names: vec![name.into()],
            no_provision: false,
        }
    }

    const VAGRANT_NET: &str = "Name:            vagrantnet-vbox1\nGUID:            5cab\n\n\
        State:           Enabled\nNetworkMask:     255.255.255.0\nLowerIP:         192.168.1.0\n\
        UpperIP:         192.168.1.0\n";

    #[test]
    fn import_failure_over_leftover_files_tells_where_to_look() {
        let e = "VBoxManage import failed: VMDK: could not create new file 'x.vmdk' (VERR_ALREADY_EXISTS)";
        let hinted = leftover_hint(e.into(), "Ubuntu-k8s-1.0.0-arm64-base(k8slab)");
        assert!(hinted.starts_with(e), "{hinted}");
        assert!(
            hinted.ends_with(
                "(k8slab-base/Ubuntu-k8s-1.0.0-arm64-base(k8slab)). If no k8slab lab VMs exist, delete that \
                 folder and run `k8slab up` again."
            ),
            "{hinted}"
        );
        // 다른 실패에는 붙이지 않는다
        assert_eq!(leftover_hint("disk full".into(), "x"), "disk full");
    }

    #[test]
    fn keeps_the_base_vm_visible_when_the_user_set_it() {
        let (roots, dir) = setup("hide");
        let fake = Fake::default();
        // 이전 버전이 만든 기본 VM을 사용자가 다시 보이게 해 두었다
        let base = "Ubuntu-k8s-1.0.0-arm64-base(k8slab)";
        fake.add_vm(base, "poweroff", &[]);
        fake.extradata
            .borrow_mut()
            .insert(format!("{base} GUI/HideFromManager"), "false".into());
        let (e, _) = env(&fake, roots, &[], true);
        up(&e, &dir, &lab::parse(LAB).unwrap(), &Options::default()).unwrap();
        assert!(fake.has("clonevm") && !fake.has("import") && !fake.has("setextradata"));
    }

    /// VirtualBox의 VM 폴더가 있는 가짜. 기본 VM은 이미 있고 숨겨져 있다
    fn with_machine_folder(name: &str) -> (PathBuf, PathBuf, Fake) {
        let (roots, dir) = setup(name);
        let fake = Fake {
            machine_folder: Some(dir.parent().unwrap().join("vms")),
            ..Fake::default()
        };
        let base = "Ubuntu-k8s-1.0.0-arm64-base(k8slab)";
        fake.add_vm(base, "poweroff", &[]);
        fake.set_hidden(base);
        (roots, dir, fake)
    }

    #[test]
    fn registers_clones_visible_and_in_the_lab_group() {
        let (roots, dir, fake) = with_machine_folder("visible");
        let (e, _) = env(&fake, roots, &[], true);
        up(&e, &dir, &lab::parse(LAB).unwrap(), &Options::default()).unwrap();
        for vm in ["cp-k8s(lab)", "w1-k8s(lab)", "w2-k8s(lab)"] {
            // 등록하는 순간부터 맞아야 열려 있는 관리자 창에도 맞게 보인다
            assert_eq!(fake.registered_group.borrow()[vm], "/k8s-lab");
            assert!(!fake.hidden(vm), "{vm}");
        }
        assert!(!fake.has("--register") && !fake.has("setextradata"));
        assert!(fake.hidden("Ubuntu-k8s-1.0.0-arm64-base(k8slab)"));
    }

    #[test]
    fn clones_stay_visible_when_the_settings_cannot_be_edited() {
        // 모르는 모양이거나 VirtualBox가 고친 파일을 받지 않으면 그대로 등록한 뒤 숨김 값을 지운다
        for (name, odd, reject) in [("odd", true, None), ("reject", false, Some("/k8s-lab"))] {
            let (roots, dir, mut fake) = with_machine_folder(name);
            fake.odd_settings = odd;
            fake.reject_group = reject.map(str::to_string);
            let (e, _) = env(&fake, roots, &[], true);
            up(&e, &dir, &lab::parse(LAB).unwrap(), &Options::default()).unwrap();
            assert!(!fake.hidden("cp-k8s(lab)"), "{name}");
            assert!(fake.has("setextradata uuid-cp-k8s(lab) GUI/HideFromManager"));
            assert!(fake.has("modifyvm uuid-cp-k8s(lab) --groups /k8s-lab"));
        }
        // 파일 이름을 짐작할 수 없는 VM 이름은 바로 등록한다
        let (roots, dir, fake) = with_machine_folder("name");
        let (e, _) = env(&fake, roots, &[], true);
        let lab = lab::parse(&LAB.replace("cp-k8s(lab)", "cp:k8s")).unwrap();
        up(&e, &dir, &lab, &Options::default()).unwrap();
        assert!(fake.has("--name cp:k8s --uuid uuid-cp:k8s --register"));
        assert!(!fake.hidden("cp:k8s"));
    }

    #[test]
    fn shows_vms_hidden_by_an_earlier_version() {
        let (roots, dir, fake) = with_machine_folder("unhide");
        let log = GuestLog::default();
        let (e, _) = env_with(&fake, roots, &[], true, &log);
        let lab = lab::parse(LAB).unwrap();
        up(&e, &dir, &lab, &Options::default()).unwrap();
        let told = || {
            let p = log.printed.borrow();
            p.iter().filter(|l| l.contains("no longer hidden")).count()
        };
        assert_eq!(told(), 0);
        // 실행 중이어도 푼다. 여러 대여도 1번만 알린다
        fake.set_hidden("cp-k8s(lab)");
        fake.set_hidden("w1-k8s(lab)");
        up(&e, &dir, &lab, &Options::default()).unwrap();
        assert!(!fake.hidden("cp-k8s(lab)") && !fake.hidden("w1-k8s(lab)"));
        assert_eq!(told(), 1);
        assert!(log.printed.borrow().iter().all(|l| l.chars().count() <= 80));
    }

    #[test]
    fn hides_base_vms_made_by_an_earlier_version() {
        let (roots, dir) = setup("hidebase");
        let fake = Fake::default();
        let (e, _) = env(&fake, roots, &[], true);
        let lab = lab::parse(LAB).unwrap();
        up(&e, &dir, &lab, &Options::default()).unwrap();
        let base = "Ubuntu-k8s-1.0.0-arm64-base(k8slab)";
        let old = "Ubuntu-k8s-0.9.0-arm64-base(k8slab)";
        // 이전 버전이 만든 기본 VM에는 숨기는 값이 없다. 새로 만들 노드가 없어도 숨긴다
        fake.extradata.borrow_mut().clear();
        fake.add_vm(old, "poweroff", &[]);
        fake.add_vm("my-base", "poweroff", &[]);
        up(&e, &dir, &lab, &Options::default()).unwrap();
        assert!(fake.hidden(base) && fake.hidden(old));
        // 이름이 다른 VM과 실습 VM은 건드리지 않는다
        assert!(!fake.hidden("my-base") && !fake.hidden("cp-k8s(lab)"));
        // 사용자가 다시 보이게 한 것(값이 있음)은 그대로 둔다
        fake.extradata
            .borrow_mut()
            .insert(format!("{base} GUI/HideFromManager"), "false".into());
        up(&e, &dir, &lab, &Options::default()).unwrap();
        assert!(!fake.hidden(base) && fake.hidden(old));
    }

    #[test]
    fn removes_only_its_own_unregistered_clone() {
        let (roots, dir, fake) = with_machine_folder("half");
        let (e, _) = env(&fake, roots, &[], true);
        let lab = lab::parse(LAB).unwrap();
        up(&e, &dir, &lab, &Options::default()).unwrap();
        let vm = dir.parent().unwrap().join("vms/cp-k8s(lab)");
        let cfg = vm.join("cp-k8s(lab).vbox");
        // 등록하기 전에 중단된 상태: 파일과 기록은 있고 등록은 없다
        fake.vms.borrow_mut().remove("cp-k8s(lab)");
        std::fs::write(vm.join("half"), "").unwrap();
        up(&e, &dir, &lab, &Options::default()).unwrap();
        assert!(!vm.join("half").exists() && cfg.exists());
        assert!(fake.vms.borrow().contains_key("cp-k8s(lab)"));
        // 켠 적이 있거나 UUID가 다르면 지우지 않는다
        fake.vms.borrow_mut().remove("cp-k8s(lab)");
        assert!(!discard_unregistered(&e, "cp-k8s(lab)", "uuid-other"));
        std::fs::create_dir(vm.join("Logs")).unwrap();
        assert!(!discard_unregistered(&e, "cp-k8s(lab)", "uuid-cp-k8s(lab)"));
        assert!(up(&e, &dir, &lab, &Options::default()).is_err());
        assert!(cfg.exists());
    }

    #[test]
    fn creates_and_boots_in_order() {
        let (roots, dir) = setup("fresh");
        let fake = Fake::default();
        let (e, waited) = env(&fake, roots, &[], true);
        let lab = lab::parse(LAB).unwrap();
        up(&e, &dir, &lab, &Options::default()).unwrap();
        assert!(fake.has(
            "hostonlynet add --name k8slab-192.168.1 --netmask 255.255.255.0 --lower-ip 192.168.1.1 \
             --upper-ip 192.168.1.254 --enable"
        ));
        assert!(fake.has("snapshot Ubuntu-k8s-1.0.0-arm64-base(k8slab) take base"));
        // 기본 VM은 관리자 창의 목록에서 숨긴다
        assert!(
            fake.has("setextradata Ubuntu-k8s-1.0.0-arm64-base(k8slab) GUI/HideFromManager true")
        );
        assert!(fake.has(
            "clonevm Ubuntu-k8s-1.0.0-arm64-base(k8slab) --snapshot base --options link --name cp-k8s(lab) --uuid uuid-cp-k8s(lab) --register"
        ));
        assert!(fake.has("modifyvm uuid-cp-k8s(lab) --macaddress1 08002726B90E"));
        assert!(fake.has(
            "modifyvm uuid-cp-k8s(lab) --groups /k8s-lab --cpus 2 --memory 2048 --nic1 nat \
             --nic2 hostonlynet --host-only-net2 k8slab-192.168.1 --nictype2 82540EM --cableconnected2 on \
             --audio-enabled off"
        ));
        // box의 기본 규칙을 지우고 SSH 규칙 1개만 남는다
        assert_eq!(fake.rules("cp-k8s(lab)"), ["ssh,tcp,,60010,,22"]);
        assert_eq!(*waited.borrow(), vec![60010, 60101, 60102]);
        let s = State::load(&dir).unwrap();
        assert_eq!(s.nodes["w2-k8s"].uuid, "uuid-w2-k8s(lab)");
        assert_eq!(s.nodes["w2-k8s"].vm, "w2-k8s(lab)");

        // 다시 실행하면 실행 중인 VM은 건너뛰고 box도 찾지 않는다
        fake.log.borrow_mut().clear();
        up(&e, &dir, &lab, &Options::default()).unwrap();
        assert!(!fake.has("clonevm") && !fake.has("startvm") && !fake.has("snapshot"));

        // 꺼진 VM은 설정을 다시 적용하고 부팅한다. 규칙은 1개만 남고 MAC은 다시 바꾸지 않는다
        fake.set_state("cp-k8s(lab)", "poweroff");
        fake.log.borrow_mut().clear();
        up(&e, &dir, &lab, &Options::default()).unwrap();
        assert_eq!(fake.rules("cp-k8s(lab)"), ["ssh,tcp,,60010,,22"]);
        assert!(fake.has("startvm uuid-cp-k8s(lab)") && !fake.has("--macaddress1"));
    }

    #[test]
    fn downloads_missing_box_then_imports_it() {
        let (_, dir) = setup("download");
        let empty = dir.parent().unwrap().join("empty-boxes");
        let data = boxes::testserver::box_file(true, 5000);
        let url = boxes::testserver::catalog_server(data.clone(), boxes::testserver::sha256(&data));
        let fake = Fake::default();
        let (mut e, _) = env(&fake, empty.clone(), &[], true);
        e.arch = "amd64";
        let lab = lab::parse(&LAB.replace(
            "group = \"/k8s-lab\"",
            &format!("group = \"/k8s-lab\"\nbox_url = \"{url}\""),
        ))
        .unwrap();
        up(&e, &dir, &lab, &Options::default()).unwrap();
        // Windows에서도 맞도록 경로를 구성 요소마다 join한다
        let ovf = [
            "sysnet4admin-VAGRANTSLASH-Ubuntu-k8s",
            "1.0.0",
            "amd64",
            "virtualbox",
            "box.ovf",
        ]
        .iter()
        .fold(empty.clone(), |p, c| p.join(c));
        assert!(fake.has(&format!("import {}", ovf.display())));
        assert!(fake.has("--vmname Ubuntu-k8s-1.0.0-amd64-base(k8slab)"));
        assert!(fake.has("modifyvm uuid-cp-k8s(lab) --macaddress1 080027000001"));
    }

    #[test]
    fn existing_vms_need_no_box() {
        let (roots, dir) = setup("nobox");
        let fake = Fake::default();
        let (e, _) = env(&fake, roots.clone(), &[], true);
        let lab = lab::parse(LAB).unwrap();
        up(&e, &dir, &lab, &Options::default()).unwrap();
        std::fs::remove_dir_all(&roots).unwrap();
        for n in ["cp-k8s(lab)", "w1-k8s(lab)", "w2-k8s(lab)"] {
            fake.set_state(n, "poweroff");
        }
        up(&e, &dir, &lab, &Options::default()).unwrap();
    }

    #[test]
    fn reuses_network_and_checks_collisions_like_vagrant() {
        let (roots, dir) = setup("nets");
        let fake = Fake::default();
        *fake.hostonlynets.borrow_mut() = VAGRANT_NET.into();
        // 실습 VM이 실행 중이면 VirtualBox의 bridge100이 192.168.1.1로 보인다. 충돌이 아니다.
        // 192.168.0.0/16 Wi-Fi도 네트워크 주소가 달라 충돌이 아니다(베이그런트와 같다)
        *fake.bridged.borrow_mut() = "Name:            bridge100\nIPAddress:       192.168.1.1\n\
            NetworkMask:     255.255.255.0\nStatus:          Up\n\nName:            en0: Wi-Fi\n\
            IPAddress:       192.168.0.5\nNetworkMask:     255.255.0.0\nStatus:          Up\n"
            .into();
        let (e, _) = env(&fake, roots, &[], true);
        up(&e, &dir, &lab::parse(LAB).unwrap(), &Options::default()).unwrap();
        assert!(!fake.has("hostonlynet add"));
        assert!(fake.has("--host-only-net2 vagrantnet-vbox1"));
        // 베이그런트가 만든 .0~.0 망은 macOS 27.3에서 켜지지 않으므로 범위를 넓혀 사용한다
        assert!(fake.has(
            "hostonlynet modify --name vagrantnet-vbox1 --lower-ip 192.168.1.1 --upper-ip 192.168.1.254"
        ));

        // 호스트 Wi-Fi가 실습 대역과 같고 그 대역의 호스트 전용 네트워크가 아직 없으면 멈춘다
        let (roots2, dir2) = setup("clash2");
        let fake2 = Fake::default();
        *fake2.bridged.borrow_mut() =
            "Name:            en0: Wi-Fi\nIPAddress:       192.168.2.30\n\
            NetworkMask:     255.255.255.0\nStatus:          Up\n"
                .into();
        let (e2, _) = env(&fake2, roots2, &[], true);
        let lab2 = lab::parse(&LAB.replace("192.168.1.", "192.168.2.")).unwrap();
        let err = up(&e2, &dir2, &lab2, &Options::default()).unwrap_err();
        assert!(
            err.contains("192.168.2.0/24") && err.contains("en0"),
            "{err}"
        );
    }

    #[test]
    fn widens_empty_network_only_when_no_running_vm_uses_it() {
        let modify =
            "hostonlynet modify --name vagrantnet-vbox1 --lower-ip 192.168.1.1 --upper-ip 192.168.1.254";
        let run = |name: &str, nets: &str, other_net: Option<&str>, host_only_net: bool| {
            let (roots, dir) = setup(name);
            let fake = Fake::default();
            *fake.hostonlynets.borrow_mut() = nets.into();
            *fake.hostonlyifs.borrow_mut() =
                "Name:            VirtualBox Host-Only Ethernet Adapter #2
\
                IPAddress:       192.168.1.1\nNetworkMask:     255.255.255.0\n"
                    .into();
            if let Some(net) = other_net {
                fake.add_vm("other", "running", &[]);
                fake.vm_nets.borrow_mut().insert("other".into(), net.into());
            }
            let (e, _) = env(&fake, roots, &[], host_only_net);
            up(&e, &dir, &lab::parse(LAB).unwrap(), &Options::default()).unwrap();
            let log = fake.log.borrow().join("\n");
            log
        };
        // 다른 망에 연결된 VM만 실행 중이면 넓힌다
        assert!(run("widen", VAGRANT_NET, Some("vagrantnet-vbox2"), true).contains(modify));
        // 그 망에 연결된 VM이 실행 중이면 이 macOS는 빈 범위로도 망을 띄운다는 뜻이므로 그대로 둔다
        let busy = run("widen-busy", VAGRANT_NET, Some("vagrantnet-vbox1"), true);
        assert!(!busy.contains("hostonlynet modify"));
        assert!(busy.contains("--host-only-net2 vagrantnet-vbox1"));
        // 범위가 있는 망은 그대로 둔다
        let ranged = VAGRANT_NET
            .replace(
                "LowerIP:         192.168.1.0",
                "LowerIP:         192.168.1.1",
            )
            .replace(
                "UpperIP:         192.168.1.0",
                "UpperIP:         192.168.1.254",
            );
        assert!(!run("widen-ok", &ranged, None, true).contains("hostonlynet modify"));
        // Windows 어댑터는 해당하지 않는다
        assert!(!run("widen-win", VAGRANT_NET, None, false).contains("hostonlynet modify"));
    }

    #[test]
    fn windows_adapter_is_removed_when_ip_fails() {
        let (roots, dir) = setup("win");
        let fake = Fake {
            fail_ipconfig: true,
            ..Default::default()
        };
        let (e, _) = env(&fake, roots, &[], false);
        assert!(up(&e, &dir, &lab::parse(LAB).unwrap(), &Options::default()).is_err());
        assert!(fake.has("hostonlyif remove VirtualBox Host-Only Ethernet Adapter #2"));
    }

    #[test]
    fn showvminfo_failing_for_a_moment_does_not_stop_ssh_wait() {
        let (roots, _) = setup("flaky-info");
        let fake = Fake::default();
        fake.add_vm("cp-k8s(lab)", "running", &[]);
        let (mut e, _) = env(&fake, roots, &[], false);
        e.wait_ssh = Box::new(|_, _, alive| {
            if alive() {
                Ok(())
            } else {
                Err("stopped".into())
            }
        });
        fake.not_ready.set(1);
        wait(&e, "uuid-cp-k8s(lab)", 60010).unwrap();
        fake.set_state("cp-k8s(lab)", "aborted");
        assert_eq!(
            wait(&e, "uuid-cp-k8s(lab)", 60010).unwrap_err(),
            "stopped (VM state: aborted)"
        );
    }

    #[test]
    fn ssh_timeout_explains_windows_hypervisor() {
        let (roots, dir) = setup("hyperv");
        let fake = Fake::default();
        let (mut e, _) = env(&fake, roots, &[], false);
        e.wait_ssh = Box::new(|_, _, _| {
            Err(
                "Could not log in over SSH (127.0.0.1:60010) within 5m: connection timed out"
                    .into(),
            )
        });
        let lab = lab::parse(LAB).unwrap();
        let err = up(&e, &dir, &lab, &only("cp-k8s")).unwrap_err();
        assert!(!err.contains(HYPERVISOR_HINT));
        e.hypervisor = true;
        let err = up(&e, &dir, &lab, &only("cp-k8s")).unwrap_err();
        assert!(err.starts_with("Could not log in") && err.ends_with(HYPERVISOR_HINT));
    }

    #[test]
    fn windows_hypervisor_shows_settings_and_stops_when_declined() {
        let (roots, dir) = setup("hyperv-ask");
        let fake = Fake::default();
        let (mut e, _) = env(&fake, roots, &[], false);
        e.hypervisor = true;
        e.host_settings = Box::new(|| {
            parse_host_settings(
                "HypervisorPlatform=0\r\nVirtualMachinePlatform=1\r\nCredentialGuard=0\r\n",
            )
        });
        let shown = Rc::new(RefCell::new(String::new()));
        let s = shown.clone();
        e.ask_continue = Box::new(move |m| {
            *s.borrow_mut() = m.to_string();
            false
        });
        let lab = lab::parse(LAB).unwrap();
        let err = up(&e, &dir, &lab, &Options::default()).unwrap_err();
        assert!(err.starts_with("Canceled"), "{err}");
        let text = shown.borrow().clone();
        // HOST_SETTINGS 순서로, 없는 설정(Hyper-V 등)은 빼고 표로 맞춰 보여 준다
        assert!(text.contains(
            "    Setting                      Current  Recommended\n    Virtual Machine Platform     On       Off\n    Windows Hypervisor Platform  Off      Off\n    Credential Guard             Off      Off\n"
        ), "{text}");
        assert!(!text.contains("Hyper-V ") && !text.contains("Found no setting"));
        // 묻기 전에는 네트워크, box, VM을 건드리지 않는다
        assert!(!fake.has("hostonlyif") && !fake.has("import") && !fake.has("clonevm"));

        // 켜진 설정을 찾지 못하면 다른 설정일 수 있다고 알린다
        assert!(
            hypervisor_notice(&[("Virtual Machine Platform", false)]).contains("Found no setting")
        );
        // 설정을 읽지 못해도 묻고, 진행하면 그대로 부팅한다
        e.host_settings = Box::new(Vec::new);
        let s = shown.clone();
        e.ask_continue = Box::new(move |m| {
            *s.borrow_mut() = m.to_string();
            true
        });
        up(&e, &dir, &lab, &only("cp-k8s")).unwrap();
        assert!(shown.borrow().contains("Could not read"));
        assert!(fake.has("startvm uuid-cp-k8s(lab) --type headless"));

        // 실행 중인 VM만 있으면 묻지 않는다
        e.ask_continue = Box::new(|_| panic!("부팅할 VM이 없으면 묻지 않습니다"));
        up(&e, &dir, &lab, &only("cp-k8s")).unwrap();
    }

    #[test]
    fn notices_fit_in_80_columns() {
        let all: Vec<(&str, bool)> = HOST_SETTINGS.iter().map(|(_, n)| (*n, true)).collect();
        for text in [
            hypervisor_notice(&all),
            hypervisor_notice(&[("Virtual Machine Platform", false)]),
            hypervisor_notice(&[]),
            reboot_notice(&["cp-k8s-1.35.0"]),
        ] {
            for line in text.lines() {
                assert!(
                    display_width(line) <= 80,
                    "{} 칸: {line}",
                    display_width(line)
                );
            }
        }
        assert_eq!(display_width("가상 머신 플랫폼"), 16);
    }

    #[test]
    fn windows_hypervisor_boots_with_one_cpu_then_adds_the_rest() {
        let (roots, dir) = setup("hotplug");
        let fake = Fake::default();
        let guest = GuestLog::default();
        let (mut e, _) = env_with(&fake, roots, &[], false, &guest);
        e.hypervisor = true;
        let lab = lab::parse(LAB).unwrap();
        up(&e, &dir, &lab, &Options::default()).unwrap();
        let log = fake.log.borrow().clone();
        let at = |s: &str| {
            log.iter()
                .position(|l| l == s)
                .unwrap_or_else(|| panic!("{s} 없음: {log:#?}"))
        };
        // CPU 2개인 cp: 핫플러그를 켜고 CPU 1번을 뺀 채 부팅하고, SSH가 된 뒤 꽂는다
        let unplug = at("modifyvm uuid-cp-k8s(lab) --unplug-cpu 1");
        assert!(at("modifyvm uuid-cp-k8s(lab) --cpu-hotplug on") < unplug);
        assert!(unplug < at("startvm uuid-cp-k8s(lab) --type headless"));
        assert!(
            at("startvm uuid-cp-k8s(lab) --type headless")
                < at("controlvm uuid-cp-k8s(lab) plugcpu 1")
        );
        assert_eq!(guest.count("/sys/devices/system/cpu/cpu$i"), 1);
        assert!(guest.count("\"0-1\"") == 1);
        assert!(reboot_notice(&["cp-k8s"]).ends_with(
            "To restart the VM, run these commands instead of reboot.\n\n      k8slab halt cp-k8s\n      k8slab up cp-k8s"
        ));
        // CPU 수를 정하지 않은 워커는 그대로 부팅한다
        assert!(!fake.has("modifyvm uuid-w1-k8s(lab) --cpu-hotplug"));
        assert!(!fake.has("controlvm uuid-w1-k8s(lab) plugcpu"));
    }

    #[test]
    fn stops_on_vm_from_elsewhere_before_touching_anything() {
        let (roots, dir) = setup("clash");
        let fake = Fake::default();
        fake.add_vm("cp-k8s(lab)", "poweroff", &[]);
        let (e, _) = env(&fake, roots, &[], true);
        let err = up(&e, &dir, &lab::parse(LAB).unwrap(), &Options::default()).unwrap_err();
        assert!(
            err.contains("cp-k8s(lab)") && err.contains("vagrant destroy"),
            "{err}"
        );
        assert!(!fake.has("clonevm") && !fake.has("import") && !fake.has("hostonlynet"));
    }

    #[test]
    fn adopts_vm_cloned_before_interruption() {
        let (roots, dir) = setup("adopt");
        let fake = Fake::default();
        fake.add_vm("cp-k8s(lab)", "poweroff", &[]);
        let mut s = State::default();
        s.nodes.insert(
            "cp-k8s".into(),
            NodeState {
                vm: "cp-k8s(lab)".into(),
                uuid: String::new(),
                provision: Provision::None,
                early: false,
            },
        );
        s.save(&dir).unwrap();
        let (e, _) = env(&fake, roots, &[], true);
        up(&e, &dir, &lab::parse(LAB).unwrap(), &only("cp-k8s")).unwrap();
        assert_eq!(
            State::load(&dir).unwrap().nodes["cp-k8s"].uuid,
            "uuid-cp-k8s(lab)"
        );
        assert!(!fake.has("clonevm"));
    }

    #[test]
    fn recreates_when_recorded_vm_is_gone_and_cleans_failed_clone() {
        let (roots, dir) = setup("stale");
        let mut s = State::default();
        s.nodes.insert(
            "cp-k8s".into(),
            NodeState {
                vm: "cp-k8s(lab)".into(),
                uuid: "uuid-gone".into(),
                provision: Provision::Done,
                early: false,
            },
        );
        s.save(&dir).unwrap();
        let fake = Fake {
            fail_clone: true,
            ..Default::default()
        };
        let (e, _) = env(&fake, roots, &[], true);
        assert!(up(&e, &dir, &lab::parse(LAB).unwrap(), &only("cp-k8s")).is_err());
        assert!(fake.has("clonevm") && fake.has("unregistervm uuid-cp-k8s(lab) --delete"));
        assert!(State::load(&dir).unwrap().nodes.is_empty());
    }

    #[test]
    fn saved_paused_and_busy_ports() {
        let (roots, dir) = setup("states");
        let fake = Fake::default();
        let guest = GuestLog::default();
        let (e, waited) = env_with(&fake, roots.clone(), &[60101], true, &guest);
        let lab = lab::parse(LAB).unwrap();
        up(&e, &dir, &lab, &Options::default()).unwrap();
        assert_eq!(guest.count("date -s"), 0);
        // 60101이 사용 중이라 w1은 2200을 사용한다
        assert_eq!(*waited.borrow(), vec![60010, 2200, 60102]);
        assert_eq!(fake.rules("w1-k8s(lab)"), ["ssh,tcp,,2200,,22"]);

        fake.set_state("cp-k8s(lab)", "saved");
        fake.set_state("w2-k8s(lab)", "paused");
        fake.log.borrow_mut().clear();
        guest.clear();
        // 게스트를 지금에 맞추지 못해도 계속한다
        *guest.fail.borrow_mut() = Some("ss -tK");
        up(&e, &dir, &lab, &Options::default()).unwrap();
        assert!(fake.has("startvm uuid-cp-k8s(lab)"));
        assert!(fake.has("controlvm uuid-w2-k8s(lab) resume"));
        // 저장된 상태에서 켠 VM만 시계를 맞추고 옛 연결을 끊는다. 일시 정지한 VM과 실행 중인 VM은 그대로 둔다
        let resumed: Vec<u16> = guest.sent.borrow().iter().map(|(p, _)| *p).collect();
        assert_eq!(resumed, [60010]);
        assert_eq!(guest.count("not dst 192.168.1.10 "), 1);
        assert!(!fake.has("modifyvm uuid-cp-k8s(lab)"));
        // 저장된 VM은 링크를 내리지 않게 하고 켠다. 그 값은 켠 뒤에 남기지 않는다
        let log: Vec<String> = fake
            .log
            .borrow()
            .iter()
            .filter(|l| l.contains("LinkUpDelay") || l.starts_with("startvm"))
            .map(|l| l.replace("uuid-cp-k8s(lab) VBoxInternal/Devices/e1000/", "NIC "))
            .collect();
        assert_eq!(
            log,
            [
                "setextradata NIC 0/Config/LinkUpDelay 0",
                "setextradata NIC 1/Config/LinkUpDelay 0",
                "startvm uuid-cp-k8s(lab) --type headless",
                "setextradata NIC 0/Config/LinkUpDelay",
                "setextradata NIC 1/Config/LinkUpDelay",
            ]
        );
        assert!(!fake
            .extradata
            .borrow()
            .keys()
            .any(|k| k.contains("LinkUpDelay")));

        // 저장된 VM의 포트를 다른 프로그램이 사용하면 멈춘다
        fake.set_state("cp-k8s(lab)", "saved");
        let (e2, _) = env(&fake, roots, &[60010], true);
        assert!(up(&e2, &dir, &lab, &only("cp-k8s"))
            .unwrap_err()
            .contains("60010"));
    }

    #[test]
    fn default_vm_without_ip_or_port() {
        let (roots, dir) = setup("default");
        let fake = Fake::default();
        let (e, waited) = env(&fake, roots, &[], true);
        let lab =
            lab::parse("[lab]\nbox = \"sysnet4admin/Ubuntu-k8s\"\n[[node]]\nname = \"default\"\n")
                .unwrap();
        up(&e, &dir, &lab, &Options::default()).unwrap();
        let name = default_vm_name(dir.file_name().unwrap().to_str().unwrap(), "default");
        assert_eq!(fake.rules(&name), ["ssh,tcp,127.0.0.1,2222,,22"]);
        assert_eq!(*waited.borrow(), vec![2222]);
        assert!(!fake.has("--nic2") && !fake.has("hostonlynet"));
        // 저장된 상태에서 켤 때 이 VM에 없는 NIC2의 링크 설정은 넣지 않는다
        fake.set_state(&name, "saved");
        up(&e, &dir, &lab, &Options::default()).unwrap();
        assert!(fake.has("e1000/0/Config/LinkUpDelay 0") && !fake.has("e1000/1/"));
        assert_eq!(fake.vms.borrow()[&name].state, "running");
    }

    #[test]
    fn port_rules() {
        let busy = |set: &'static [u16]| move |p: u16| set.contains(&p);
        assert_eq!(
            choose_port(Some(60010), &busy(&[])).unwrap(),
            (60010, false)
        );
        assert_eq!(choose_port(None, &busy(&[])).unwrap(), (2222, false));
        assert_eq!(
            choose_port(None, &busy(&[2222, 2200])).unwrap(),
            (2201, true)
        );
        assert_eq!(
            choose_port(Some(60010), &busy(&[60010])).unwrap(),
            (2200, true)
        );
        assert!(choose_port(Some(1), &|_| true).is_err());
    }

    #[test]
    fn names_vm_like_vagrant() {
        assert_eq!(default_vm_name("2.1.3", "default"), "213_default");
        assert_eq!(
            default_vm_name("k8s-adv", "cp-k8s-1.35.1"),
            "k8s-adv_cp-k8s-1351"
        );
    }

    #[test]
    fn unknown_name_is_an_error() {
        let (roots, dir) = setup("names");
        let fake = Fake::default();
        let (e, _) = env(&fake, roots, &[], true);
        let err = up(&e, &dir, &lab::parse(LAB).unwrap(), &only("w9-k8s")).unwrap_err();
        assert!(err.contains("w9-k8s") && err.contains("cp-k8s"), "{err}");
    }
}
