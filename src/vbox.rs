//! `VBoxManage` 실행과 출력 읽기. 실행은 `Runner`를 거치므로 시험에서는 가짜 실행기로 바꾼다.
//!
//! 베이그런트처럼 `LANG=C`로 실행해 영어 출력을 읽고 잠금 오류는 잠시 뒤 다시 실행한다(`driver/base.rb`).

use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// 명령 1번의 결과
#[derive(Debug, Clone, Default)]
pub struct Output {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

/// `VBoxManage` 인자를 받아 실행한다
pub trait Runner {
    fn run(&self, args: &[String]) -> Result<Output, String>;

    /// `limit` 안에 끝나지 않으면 그 명령을 끝내고 None을 돌려준다. 강제로 전원을 끊을 때만 사용한다([`Vbox::poweroff_or_kill`]).
    /// 그 밖의 호출은 끝날 때까지 기다린다
    fn run_within(&self, args: &[String], _limit: Duration) -> Result<Option<Output>, String> {
        self.run(args).map(Some)
    }

    /// 그 VM의 프로세스(VBoxHeadless)를 끝내고 끝낸 수를 돌려준다
    fn kill_vm_process(&self, _uuid: &str) -> Result<usize, String> {
        Ok(0)
    }
}

/// 실제 `VBoxManage`
pub struct VBoxManage {
    path: PathBuf,
    /// 실행할 폴더([`work_dir`])
    dir: Option<PathBuf>,
}

/// 7일이 지난 VirtualBox 로그는 지운다
const LOG_AGE: Duration = Duration::from_secs(7 * 24 * 3600);

/// `VBoxManage`를 실행할 폴더(`~/.k8slab/vbox`). `VBoxManage`가 VirtualBox 서비스(VBoxSVC)를 시작하면 서비스는 그 폴더를 작업
/// 폴더로 삼고, VM을 끌 때마다(`halt`, `destroy`) 네트워크 장치 로그(`<시각>-VBoxHeadless-<PID>.log`)를 거기에 남긴다(macOS,
/// VirtualBox 7.2.8에서 확인). 실습 폴더에 쌓이지 않게 여기서 실행하고 7일이 지난 로그는 지운다. 만들지 못하면 지금 폴더에서
/// 실행한다
fn work_dir() -> Option<PathBuf> {
    let d = crate::boxes::data_dir()?.join("vbox");
    std::fs::create_dir_all(&d).ok()?;
    prune(&d, LOG_AGE);
    Some(d)
}

/// `dir`에서 `age`보다 오래된 VirtualBox 로그를 지운다
fn prune(dir: &Path, age: Duration) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|d| d > age);
        if old && name.contains("-VBoxHeadless-") && name.ends_with(".log") {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

impl VBoxManage {
    /// `VBoxManage`를 찾는다. Windows는 설치 프로그램이 남기는 `VBOX_MSI_INSTALL_PATH`를 먼저 본다
    pub fn find() -> Result<Self, String> {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if cfg!(windows) {
            if let Some(dir) = std::env::var_os("VBOX_MSI_INSTALL_PATH") {
                candidates.push(PathBuf::from(dir).join("VBoxManage.exe"));
            }
            candidates.push(PathBuf::from(
                r"C:\Program Files\Oracle\VirtualBox\VBoxManage.exe",
            ));
        } else {
            candidates.push(PathBuf::from("/usr/local/bin/VBoxManage"));
            candidates.push(PathBuf::from(
                "/Applications/VirtualBox.app/Contents/MacOS/VBoxManage",
            ));
        }
        if let Some(found) = candidates.into_iter().find(|p| p.is_file()) {
            return Ok(VBoxManage {
                path: found,
                dir: work_dir(),
            });
        }
        let exe = if cfg!(windows) {
            "VBoxManage.exe"
        } else {
            "VBoxManage"
        };
        std::env::var_os("PATH")
            .into_iter()
            .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
            .map(|d| d.join(exe))
            .find(|p| p.is_file())
            .map(|path| VBoxManage {
                path,
                dir: work_dir(),
            })
            .ok_or_else(|| "Could not find VBoxManage. Install VirtualBox.".into())
    }
}

impl VBoxManage {
    fn command(&self, args: &[String]) -> Command {
        let mut cmd = Command::new(&self.path);
        if let Some(d) = &self.dir {
            cmd.current_dir(d);
        }
        cmd.args(args).env("LANG", "C").env("LC_ALL", "C");
        cmd
    }
}

impl Runner for VBoxManage {
    fn run(&self, args: &[String]) -> Result<Output, String> {
        let mut last = Output::default();
        for attempt in 0..3 {
            let out = self
                .command(args)
                .output()
                .map_err(|e| format!("failed to run VBoxManage: {e}"))?;
            last = Output {
                ok: out.status.success(),
                stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
            };
            // 다른 프로세스가 VM을 잠시 잡고 있으면 실패한다. 잠시 뒤 다시 실행한다
            if last.ok || !locked(&last.stderr) || attempt == 2 {
                break;
            }
            std::thread::sleep(LOCK_WAIT);
        }
        Ok(last)
    }

    fn run_within(&self, args: &[String], limit: Duration) -> Result<Option<Output>, String> {
        use std::io::Read;
        use std::process::Stdio;
        let mut child = self
            .command(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("failed to run VBoxManage: {e}"))?;
        // 출력이 파이프를 채워 멈추지 않도록 따로 읽는다
        let reader = |pipe: Option<Box<dyn Read + Send>>| {
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                if let Some(mut p) = pipe {
                    let _ = p.read_to_end(&mut buf);
                }
                buf
            })
        };
        let out = reader(
            child
                .stdout
                .take()
                .map(|p| Box::new(p) as Box<dyn Read + Send>),
        );
        let err = reader(
            child
                .stderr
                .take()
                .map(|p| Box::new(p) as Box<dyn Read + Send>),
        );
        let start = std::time::Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(s)) => break s,
                Ok(None) if start.elapsed() < limit => {
                    std::thread::sleep(Duration::from_millis(50))
                }
                Ok(None) => {
                    // 끝낸 프로세스의 자식이 파이프를 잡고 있을 수 있으므로 출력은 기다리지 않는다
                    let _ = child.kill();
                    let _ = child.wait();
                    return Ok(None);
                }
                Err(e) => return Err(format!("failed to wait for VBoxManage: {e}")),
            }
        };
        let (stdout, stderr) = (
            out.join().unwrap_or_default(),
            err.join().unwrap_or_default(),
        );
        Ok(Some(Output {
            ok: status.success(),
            stdout: String::from_utf8_lossy(&stdout).into_owned(),
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
        }))
    }

    fn kill_vm_process(&self, uuid: &str) -> Result<usize, String> {
        kill_vm_processes(uuid)
    }
}

/// `ps -axo pid=,args=`의 출력에서 그 VM의 프로세스(`VBoxHeadless ... --startvm <UUID>`)의 PID
#[cfg_attr(windows, allow(dead_code))]
fn vm_pids(ps: &str, uuid: &str) -> Vec<u32> {
    ps.lines()
        .filter(|l| l.contains("VBoxHeadless") && l.contains(uuid))
        .filter_map(|l| l.split_whitespace().next()?.parse().ok())
        .collect()
}

/// 그 VM의 프로세스를 끝내고 끝낸 수를 돌려준다. VM 프로세스가 응답하지 않으면 VBoxManage로는 전원을 끊을 수 없다
#[cfg(unix)]
fn kill_vm_processes(uuid: &str) -> Result<usize, String> {
    let out = Command::new("ps")
        .args(["-axo", "pid=,args="])
        .output()
        .map_err(|e| format!("failed to run ps: {e}"))?;
    let pids = vm_pids(&String::from_utf8_lossy(&out.stdout), uuid);
    for pid in &pids {
        let _ = Command::new("kill").args(["-9", &pid.to_string()]).status();
    }
    Ok(pids.len())
}

#[cfg(windows)]
fn kill_vm_processes(uuid: &str) -> Result<usize, String> {
    // UUID는 16진수와 `-`뿐이다. 다른 글자가 있으면 명령에 넣지 않는다
    if uuid.is_empty() || !uuid.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return Ok(0);
    }
    // Windows에서는 VM 1대가 VBoxHeadless 3개다(보호용으로 2번 다시 실행한다). VM은 마지막 것(`...-suplib-3rdchild`)이고, 이것을 끝내면
    // 나머지는 스스로 끝난다. 앞의 것부터 모두 끝내면 VM 프로세스가 끝나다 말고 남아 VBoxSVC가 어떤 명령에도 답하지 않는다
    // (Windows 10, VirtualBox 7.2.8에서 되풀이해 확인)
    let script = format!(
        "$all = @(Get-CimInstance Win32_Process -Filter \"Name='VBoxHeadless.exe'\" | \
         Where-Object {{ $_.CommandLine -like '*{uuid}*' }}); \
         $vm = @($all | Where-Object {{ $_.CommandLine -like '*suplib-3rdchild*' }}); \
         if (-not $vm.Count) {{ $vm = $all }}; \
         $vm | ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force; $_.ProcessId }}"
    );
    let out = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .map_err(|e| format!("failed to run powershell: {e}"))?;
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| l.trim().parse::<u32>().is_ok())
        .count())
}

#[cfg(not(any(unix, windows)))]
fn kill_vm_processes(_uuid: &str) -> Result<usize, String> {
    Ok(0)
}

/// VM의 상태
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VmState {
    Running,
    PowerOff,
    Saved,
    Paused,
    Aborted,
    Other(String),
}

/// 연결 복제한 VM을 둘 곳([`Vbox::clone_linked`])
pub enum CloneTo<'a> {
    /// VirtualBox에 바로 등록한다
    Registered,
    /// 이 폴더에 파일만 만들고 등록하지 않는다
    Folder(&'a Path),
}

/// 아직 등록하지 않은 복제본의 설정(`.vbox`)에서 그룹을 `group`으로 바꾸고(없으면 그룹 없음) extradata `drop`을 뺀다.
/// 복제본은 원본의 그룹과 extradata를 물려받는다. 아는 모양이 아니면 None이다
pub fn edit_clone_settings(xml: &str, group: Option<&str>, drop: &str) -> Option<String> {
    let (open, close) = ("<Groups>", "</Groups>");
    if xml.matches(open).count() != 1 || xml.matches(close).count() != 1 {
        return None;
    }
    let (start, end) = (xml.find(open)?, xml.find(close)?);
    let inner = xml.get(start + open.len()..end)?;
    let first = inner.find("<Group ")?;
    let last = inner.rfind("/>")? + 2;
    let mut out = match group {
        Some(g) => format!(
            "{}{open}{}<Group name=\"{}\"/>{}{}",
            &xml[..start],
            &inner[..first],
            escape_xml(g),
            &inner[last..],
            &xml[end..]
        ),
        None => format!("{}{}", xml[..start].trim_end(), &xml[end + close.len()..]),
    };
    let item = format!("<ExtraDataItem name=\"{drop}\"");
    while let Some(at) = out.find(&item) {
        let to = at + out[at..].find("/>")? + 2;
        let from = out[..at].trim_end().len();
        out.replace_range(from..to, "");
    }
    Some(out)
}

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

impl VmState {
    /// VirtualBox의 `VMState` 값. 베이그런트 `status`의 짧은 설명과 같다
    pub fn as_str(&self) -> &str {
        match self {
            VmState::Running => "running",
            VmState::PowerOff => "poweroff",
            VmState::Saved => "saved",
            VmState::Paused => "paused",
            VmState::Aborted => "aborted",
            VmState::Other(s) => s,
        }
    }
}

/// NAT 포트 포워딩 규칙 1개
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Forward {
    pub name: String,
    pub host_ip: String,
    pub host_port: u16,
    pub guest_port: u16,
}

/// `showvminfo --machinereadable`에서 필요한 값
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VmInfo {
    pub name: String,
    pub uuid: String,
    pub state: VmState,
    pub forwards: Vec<Forward>,
    /// VM 파일이 있는 폴더(`CfgFile`의 상위 폴더)
    pub dir: Option<PathBuf>,
    /// VM 설정 파일(`CfgFile`, `.vbox`)
    pub cfg: Option<PathBuf>,
    /// 최대 CPU 수(`cpus`). CPU 핫플러그가 켜져 있으면 꽂힌 CPU 수와 다를 수 있다
    pub cpus: Option<u32>,
    /// NIC가 연결된 macOS 호스트 전용 네트워크 이름(`hostonly-network<N>`)
    pub host_only_nets: Vec<String>,
    /// 종류가 e1000인 NIC의 장치 번호. NIC1이 0이다
    pub e1000: Vec<u32>,
    /// 연결된 디스크의 UUID. 실행 중에 스냅샷을 만들다 실패하면 VirtualBox가 연결을 잃어 비어 있다([`crate::manage::snapshot_save`])
    pub disks: Vec<String>,
}

/// VM의 CPU 핫플러그가 켜져 있는지. `showvminfo`에는 나오지 않아 설정 파일(`<CPU count="2" hotplug="true">`)에서 읽는다.
/// 읽지 못하면 false
pub fn cpu_hotplug(info: &VmInfo) -> bool {
    info.cfg
        .as_ref()
        .and_then(|c| std::fs::read_to_string(c).ok())
        .is_some_and(|s| cfg_cpu_hotplug(&s))
}

fn cfg_cpu_hotplug(cfg: &str) -> bool {
    cfg.lines()
        .any(|l| l.trim_start().starts_with("<CPU ") && l.contains("hotplug=\"true\""))
}

/// 호스트 전용 네트워크(macOS `hostonlynet`) 또는 어댑터(Windows `hostonlyif`)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostOnly {
    pub name: String,
    /// macOS 망은 하한(`LowerIP`), Windows 어댑터는 호스트 IP
    pub ip: Ipv4Addr,
    pub mask: Ipv4Addr,
    /// macOS 망의 상한(`UpperIP`). Windows 어댑터에는 없다
    pub upper: Option<Ipv4Addr>,
}

impl HostOnly {
    /// macOS 망에 DHCP로 줄 주소가 있는지. vmnet은 하한을 호스트 주소로(하한이 네트워크 주소이면 그다음 주소) 사용하고 그 뒤부터
    /// 상한까지를 DHCP 범위로 사용한다(`vmnet.h`의 `vmnet_start_address_key`). macOS 27.3은 이 범위가 비면 망을 띄우지 못하고
    /// VirtualBox는 1분을 기다린 뒤 `vmnet_start_interface returned 1001`로 VM을 켜지 못한다. 상한이 없으면(Windows) true
    pub fn has_dhcp_range(&self) -> bool {
        let Some(upper) = self.upper else {
            return true;
        };
        let lower = u32::from(self.ip);
        let host = if lower == lower & u32::from(self.mask) {
            lower.saturating_add(1)
        } else {
            lower
        };
        u32::from(upper) > host
    }
}

/// 호스트의 실제 네트워크(`list bridgedifs`)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bridged {
    pub name: String,
    pub ip: Ipv4Addr,
    pub mask: Ipv4Addr,
    pub up: bool,
}

/// `VBoxManage`를 부르는 작업 묶음
pub struct Vbox<R: Runner> {
    pub runner: R,
}

impl<R: Runner> Vbox<R> {
    fn run(&self, args: &[&str]) -> Result<Output, String> {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        self.runner.run(&args)
    }

    /// 실패하면 표준 오류를 담아 오류로 돌려준다
    fn must(&self, args: &[&str]) -> Result<String, String> {
        let out = self.run(args)?;
        // 베이그런트처럼 종료 코드가 0이어도 오류를 출력했으면 실패로 본다
        if out.ok && !out.stderr.contains("VBoxManage: error:") {
            Ok(out.stdout)
        } else {
            Err(format!(
                "VBoxManage {} failed: {}",
                args.join(" "),
                out.stderr.trim()
            ))
        }
    }

    /// (주, 부) 버전
    pub fn version(&self) -> Result<(u32, u32), String> {
        parse_version(&self.must(&["--version"])?)
    }

    /// 등록된 VM 모두의 (이름, UUID)
    pub fn vms(&self) -> Result<Vec<(String, String)>, String> {
        Ok(parse_vm_list(&self.must(&["list", "vms"])?))
    }

    pub fn running_vms(&self) -> Result<Vec<(String, String)>, String> {
        Ok(parse_vm_list(&self.must(&["list", "runningvms"])?))
    }

    /// 이름이나 UUID로 VM을 찾는다. 없으면 None
    pub fn info(&self, id: &str) -> Result<Option<VmInfo>, String> {
        let out = self.run(&["showvminfo", id, "--machinereadable"])?;
        if !out.ok {
            if out.stderr.contains("Could not find a registered machine") {
                return Ok(None);
            }
            return Err(format!(
                "VBoxManage showvminfo {id} failed: {}",
                out.stderr.trim()
            ));
        }
        parse_vm_info(&out.stdout).map(Some)
    }

    pub fn host_only_nets(&self) -> Result<Vec<HostOnly>, String> {
        Ok(parse_host_only(
            &self.must(&["list", "hostonlynets"])?,
            "LowerIP",
        ))
    }

    pub fn host_only_ifs(&self) -> Result<Vec<HostOnly>, String> {
        Ok(parse_host_only(
            &self.must(&["list", "hostonlyifs"])?,
            "IPAddress",
        ))
    }

    pub fn bridged(&self) -> Result<Vec<Bridged>, String> {
        Ok(parse_bridged(&self.must(&["list", "bridgedifs"])?))
    }

    /// macOS: 호스트 전용 네트워크를 하한 `.1`, 상한 `.254`로 만든다(`HostOnly::has_dhcp_range`). 베이그런트는 하한과 상한을
    /// 모두 대역의 첫 주소로 주는데(`driver/version_7_0.rb`) macOS 27.3에서는 그 망으로 VM이 켜지지 않는다
    pub fn create_host_only_net(&self, name: &str, network: Ipv4Addr) -> Result<(), String> {
        let (lower, upper) = host_only_range(network);
        self.must(&[
            "hostonlynet",
            "add",
            "--name",
            name,
            "--netmask",
            "255.255.255.0",
            "--lower-ip",
            &lower,
            "--upper-ip",
            &upper,
            "--enable",
        ])
        .map(|_| ())
    }

    /// macOS: 이미 있는 호스트 전용 네트워크의 범위를 하한 `.1`, 상한 `.254`로 바꾼다
    pub fn set_host_only_range(&self, name: &str, network: Ipv4Addr) -> Result<(), String> {
        let (lower, upper) = host_only_range(network);
        self.must(&[
            "hostonlynet",
            "modify",
            "--name",
            name,
            "--lower-ip",
            &lower,
            "--upper-ip",
            &upper,
        ])
        .map(|_| ())
    }

    /// Windows: 호스트 전용 어댑터를 만들고 대역의 `.1`을 준다. 만든 어댑터 이름을 돌려준다
    pub fn create_host_only_if(&self, host_ip: Ipv4Addr) -> Result<String, String> {
        let out = self.must(&["hostonlyif", "create"])?;
        let name = out
            .split('\'')
            .nth(1)
            .filter(|_| out.contains("successfully created"))
            .ok_or_else(|| {
                format!(
                    "Could not read the name of the new host-only adapter: {}",
                    out.trim()
                )
            })?
            .to_string();
        let ip = host_ip.to_string();
        let set = self.must(&[
            "hostonlyif",
            "ipconfig",
            &name,
            "--ip",
            &ip,
            "--netmask",
            "255.255.255.0",
        ]);
        // IP를 주지 못한 어댑터는 다음 실행에서 찾지 못해 계속 쌓이므로 지운다
        if let Err(e) = set {
            let _ = self.run(&["hostonlyif", "remove", &name]);
            return Err(e);
        }
        Ok(name)
    }

    pub fn import(&self, ovf: &str, name: &str, group: &str) -> Result<(), String> {
        self.must(&[
            "import", ovf, "--vsys", "0", "--vmname", name, "--group", group,
        ])
        .map(|_| ())
    }

    /// VirtualBox가 VM 폴더를 만드는 곳(`list systemproperties`의 "Default machine folder")
    pub fn machine_folder(&self) -> Result<Option<PathBuf>, String> {
        let out = self.must(&["list", "systemproperties"])?;
        Ok(out
            .lines()
            .find_map(|l| l.strip_prefix("Default machine folder:"))
            .map(|v| PathBuf::from(v.trim()))
            .filter(|p| !p.as_os_str().is_empty()))
    }

    /// VirtualBox에 등록된 디스크(`list hdds`)
    pub fn disks(&self) -> Result<Vec<Disk>, String> {
        Ok(parse_disks(&self.must(&["list", "hdds"])?))
    }

    /// 설정 파일(.vbox)로 VM을 다시 등록한다
    pub fn register(&self, cfg: &str) -> Result<(), String> {
        self.must(&["registervm", cfg]).map(|_| ())
    }

    /// VM의 등록만 지운다(파일은 둔다)
    pub fn unregister(&self, vm: &str) -> Result<(), String> {
        self.must(&["unregistervm", vm]).map(|_| ())
    }

    /// 디스크를 목록에서 뺀다(파일은 둔다)
    pub fn close_disk(&self, uuid: &str) -> Result<(), String> {
        self.must(&["closemedium", "disk", uuid]).map(|_| ())
    }

    /// VM에 적어 둔 값(`getextradata`). 없으면("No value set!") None이다
    pub fn extradata(&self, vm: &str, key: &str) -> Result<Option<String>, String> {
        let out = self.must(&["getextradata", vm, key])?;
        Ok(out
            .lines()
            .find_map(|l| l.strip_prefix("Value: "))
            .map(|v| v.trim().to_string()))
    }

    pub fn set_extradata(&self, vm: &str, key: &str, value: &str) -> Result<(), String> {
        self.must(&["setextradata", vm, key, value]).map(|_| ())
    }

    /// 값을 지운다
    pub fn clear_extradata(&self, vm: &str, key: &str) -> Result<(), String> {
        self.must(&["setextradata", vm, key]).map(|_| ())
    }

    pub fn has_snapshot(&self, vm: &str, snapshot: &str) -> Result<bool, String> {
        Ok(self.snapshots(vm)?.iter().any(|s| s == snapshot))
    }

    /// 스냅숏 이름(이름순). 스냅숏이 없으면 VBoxManage가 실패하므로 빈 목록이다(`driver/version_5_0.rb`의 `list_snapshots`)
    pub fn snapshots(&self, vm: &str) -> Result<Vec<String>, String> {
        let out = self.run(&["snapshot", vm, "list", "--machinereadable"])?;
        if !out.ok {
            return Ok(Vec::new());
        }
        let mut names: Vec<String> = out
            .stdout
            .lines()
            .filter(|l| l.starts_with("SnapshotName"))
            .filter_map(|l| {
                l.split_once('=')
                    .map(|(_, v)| v.trim().trim_matches('"').to_string())
            })
            .collect();
        names.sort();
        Ok(names)
    }

    pub fn delete_snapshot(&self, vm: &str, snapshot: &str) -> Result<(), String> {
        self.must(&["snapshot", vm, "delete", snapshot]).map(|_| ())
    }

    /// VM이 꺼져 있어야 한다
    pub fn restore_snapshot(&self, vm: &str, snapshot: &str) -> Result<(), String> {
        self.must(&["snapshot", vm, "restore", snapshot])
            .map(|_| ())
    }

    /// 전원을 바로 끊는다(베이그런트 ForcedHalt). 이미 꺼진 VM이면 성공이다. 정상 종료를 기다리던 시간이 끝나는 순간에 VM이
    /// 꺼지면 VirtualBox가 "is not currently running"으로 실패한다
    pub fn poweroff(&self, vm: &str) -> Result<(), String> {
        match self.must(&["controlvm", vm, "poweroff"]) {
            Err(_) if self.went_off(vm) => Ok(()),
            r => r.map(|_| ()),
        }
    }

    /// 전원 끊기가 실패한 뒤 VM이 꺼져 있는지. 이미 꺼져 있었거나 끄는 도중 VM 프로세스가 죽었으면(aborted) 할 일은 끝났다.
    /// 상태가 바뀌는 도중(stopping 등)이면 잠시 다시 묻는다
    fn went_off(&self, vm: &str) -> bool {
        for _ in 0..5 {
            match self.info(vm) {
                Ok(Some(i)) => match i.state {
                    VmState::PowerOff | VmState::Aborted => return true,
                    VmState::Running | VmState::Paused | VmState::Saved => return false,
                    VmState::Other(_) => {}
                },
                Ok(None) => return false,
                Err(_) => {}
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        false
    }

    /// VM 프로세스가 응답하지 않으면 그 프로세스를 끝낸다(`halt -f`, `destroy`). 끝냈으면 true다. 응답하지 않는 VM은 상태
    /// 조회(`showvminfo`)부터 끝나지 않으므로, 강제로 끄거나 지울 때는 다른 조회보다 먼저 이것을 부른다. `uuid`는 VM의
    /// UUID여야 한다
    pub fn end_if_hung(&self, uuid: &str, limit: Duration) -> Result<bool, String> {
        let args: Vec<String> = ["showvminfo", uuid, "--machinereadable"]
            .map(String::from)
            .to_vec();
        if self.runner.run_within(&args, limit)?.is_some() {
            return Ok(false);
        }
        self.kill(uuid, &args, limit)?;
        Ok(true)
    }

    /// 응답하지 않는 VM의 프로세스를 끝내고, VirtualBox가 VM이 꺼진 것을 알 때까지 기다린다. `args`는 응답이 없던 명령이다(오류에 적는다)
    fn kill(&self, uuid: &str, args: &[String], limit: Duration) -> Result<(), String> {
        if self.runner.kill_vm_process(uuid)? == 0 {
            return Err(format!(
                "VBoxManage {} did not respond within {}s, and the VM process (VBoxHeadless) was not found. \
                 End that process in Activity Monitor or Task Manager, then run the command again",
                args.join(" "),
                limit.as_secs()
            ));
        }
        // 끝낸 직후에는 상태 조회가 잠깐 실패하거나(Windows의 RPC_S_SERVER_UNAVAILABLE) running으로 나온다. 드물게 VirtualBox
        // 서비스(VBoxSVC)가 멈춰 어떤 명령에도 답하지 않으므로 조회마다 제한 시간을 둔다
        let ask: Vec<String> = ["showvminfo", uuid, "--machinereadable"]
            .map(String::from)
            .to_vec();
        for _ in 0..12 {
            if let Some(out) = self.runner.run_within(&ask, Duration::from_secs(5))? {
                let off = |i: &VmInfo| {
                    matches!(
                        i.state,
                        VmState::PowerOff | VmState::Aborted | VmState::Saved
                    )
                };
                if out.ok && parse_vm_info(&out.stdout).as_ref().is_ok_and(off) {
                    return Ok(());
                }
                std::thread::sleep(KILL_POLL);
            }
        }
        Err(
            "VirtualBox does not respond after ending the VM process. Close VirtualBox, end VBoxSVC in Activity Monitor or \
             Task Manager (or restart the computer), then run the command again. Other running VMs stop when VBoxSVC ends"
                .into(),
        )
    }

    /// 강제로 전원을 끊는다(`halt -f`, `destroy`). VM 프로세스가 응답하지 않으면 `controlvm poweroff`가 끝나지 않으므로 `limit`만큼
    /// 기다린 뒤 그 프로세스를 직접 끝낸다. 프로세스를 끝냈으면 true다. `uuid`는 VM의 UUID여야 한다(프로세스를 UUID로 찾는다)
    pub fn poweroff_or_kill(&self, uuid: &str, limit: Duration) -> Result<bool, String> {
        let args: Vec<String> = ["controlvm", uuid, "poweroff"].map(String::from).to_vec();
        let mut got = self.runner.run_within(&args, limit)?;
        for _ in 0..2 {
            // 다른 프로세스가 VM을 잠시 잡고 있으면 잠시 뒤 다시 한다(`run`과 같다)
            if !got.as_ref().is_some_and(|o| !o.ok && locked(&o.stderr)) {
                break;
            }
            std::thread::sleep(LOCK_WAIT);
            got = self.runner.run_within(&args, limit)?;
        }
        match got {
            Some(out) if out.ok && !out.stderr.contains("VBoxManage: error:") => Ok(false),
            Some(_) if self.went_off(uuid) => Ok(false),
            Some(out) => Err(format!(
                "VBoxManage {} failed: {}",
                args.join(" "),
                out.stderr.trim()
            )),
            None => {
                self.kill(uuid, &args, limit)?;
                Ok(true)
            }
        }
    }

    /// 저장된 상태를 버린다(베이그런트 DiscardState)
    pub fn discard_state(&self, vm: &str) -> Result<(), String> {
        self.must(&["discardstate", vm]).map(|_| ())
    }

    /// 스냅샷을 만든다. 실행 중인 VM은 실패해도 다시 하지 않는다([`crate::manage::snapshot_save`])
    pub fn take_snapshot(&self, vm: &str, snapshot: &str) -> Result<(), String> {
        self.must(&["snapshot", vm, "take", snapshot]).map(|_| ())
    }

    /// 기본 VM의 스냅숏에서 연결 복제한다. UUID는 미리 정해 상태에 적어 둔 값이다(복제 뒤 중단돼도 그 VM을 찾는다).
    /// MAC은 VirtualBox가 새로 만든다(NIC1은 만든 뒤 box 값으로 맞춘다)
    pub fn clone_linked(
        &self,
        base: &str,
        snapshot: &str,
        name: &str,
        uuid: &str,
        to: CloneTo,
    ) -> Result<(), String> {
        let mut args = vec![
            "clonevm",
            base,
            "--snapshot",
            snapshot,
            "--options",
            "link",
            "--name",
            name,
            "--uuid",
            uuid,
        ];
        let folder;
        match to {
            CloneTo::Registered => args.push("--register"),
            CloneTo::Folder(f) => {
                folder = f.to_string_lossy();
                args.extend(["--basefolder", &folder]);
            }
        }
        self.must(&args).map(|_| ())
    }

    pub fn modify(&self, vm: &str, args: &[String]) -> Result<(), String> {
        let mut all = vec!["modifyvm", vm];
        all.extend(args.iter().map(String::as_str));
        self.must(&all).map(|_| ())
    }

    /// 부팅한다. 종료 코드가 1이어도 출력에 성공이 있으면 성공이다(`driver/version_5_0.rb`)
    pub fn start(&self, vm: &str) -> Result<(), String> {
        let out = self.run(&["startvm", vm, "--type", "headless"])?;
        if out.ok || out.stdout.contains("successfully started") {
            Ok(())
        } else {
            Err(format!(
                "VBoxManage startvm {vm} failed: {}",
                out.stderr.trim()
            ))
        }
    }

    /// 저장된 상태에서 켠다(실행 중에 만든 스냅샷을 되돌린 VM, 상태를 저장해 둔 VM).
    ///
    /// VirtualBox는 저장된 상태를 읽으면 네트워크 카드의 링크를 5초 동안 내렸다가 올린다(`DevE1000.cpp`의 `e1kR3LoadDone`). 컴퓨터를
    /// 다른 네트워크로 옮겼을 때 게스트가 주소를 다시 받게 하려는 것이다. 그런데 저장할 때 보내던 것이 있으면 게스트의 드라이버가 그사이
    /// 카드를 재설정하다가 보내기를 끈 채로 남을 때가 있다(커널에 `Detected Tx Unit Hang`). 그 카드는 받기만 되고 저절로 풀리지 않는다.
    /// 실습 VM은 NAT와 고정 IP라 링크를 내릴 필요가 없으므로 그 시간을 0으로 해서 내리지 않게 한다. VirtualBox가 VM을 켤 때만 읽는
    /// 값이라 켠 뒤에 지운다. 값을 넣지 못해도 켜기는 한다. VM에 없는 NIC의 값을 넣으면 VirtualBox가 그 장치를 만들려다 실패해 VM이
    /// 켜지지 않으므로 있는 NIC에만 넣는다
    pub fn start_saved(&self, info: &VmInfo) -> Result<(), String> {
        let vm = &info.uuid;
        let keys: Vec<String> = info
            .e1000
            .iter()
            .map(|n| format!("VBoxInternal/Devices/e1000/{n}/Config/LinkUpDelay"))
            .collect();
        for key in &keys {
            let _ = self.set_extradata(vm, key, "0");
        }
        let started = self.start(vm);
        for key in &keys {
            let _ = self.clear_extradata(vm, key);
        }
        started
    }

    /// 실행 중인 VM에 CPU를 꽂는다(CPU 핫플러그가 켜져 있어야 한다). 꽂은 것은 설정 파일에도 남는다
    pub fn plug_cpu(&self, vm: &str, cpu: u32) -> Result<(), String> {
        self.must(&["controlvm", vm, "plugcpu", &cpu.to_string()])
            .map(|_| ())
    }

    pub fn resume(&self, vm: &str) -> Result<(), String> {
        self.must(&["controlvm", vm, "resume"]).map(|_| ())
    }

    /// VM과 디스크를 지운다(`destroy`, 만드는 도중 실패했을 때). 로그만 남은 VM 폴더도 지운다([`remove_leftover_logs`])
    pub fn delete(&self, vm: &str) -> Result<(), String> {
        let info = self.info(vm).ok().flatten();
        let dir = info.as_ref().and_then(|i| i.dir.as_deref());
        if let (Some(i), Some(d)) = (&info, dir) {
            // 실패는 넘긴다. 다른 스냅샷의 디스크도 후보에 들어가는데 연결된 디스크는 VirtualBox가 거절하므로 그대로 있다
            for uuid in lost_disks(&self.disks().unwrap_or_default(), d, &i.disks) {
                let _ = self.run(&["closemedium", "disk", uuid, "--delete"]);
            }
        }
        self.must(&["unregistervm", vm, "--delete"])?;
        if let Some(d) = dir {
            remove_leftover_logs(d);
        }
        Ok(())
    }
}

/// VM 폴더의 `Snapshots`에 있는 디스크 중 연결이 끊겼을 수 있는 것: 지금 VM에 연결되지 않았고 다른 디스크의 부모도 아니다.
///
/// 실행 중 저장이 실패한 VM을 끄지 않고 다시 저장하면(0.3.6까지의 k8slab, VirtualBox 관리자) 어디에도 연결되지 않은 디스크가 남는다.
/// 그 디스크가 있으면 `unregistervm --delete`가 부모 디스크를 지우지 못해 도중에 실패한다. VM은 목록에서만 빠지고 파일이 남아 같은
/// 이름으로 다시 만들 수도 없다
fn lost_disks<'a>(disks: &'a [Disk], dir: &Path, attached: &[String]) -> Vec<&'a str> {
    let folder = dir.join("Snapshots");
    disks
        .iter()
        .filter(|d| d.location.parent() == Some(&folder) && !attached.contains(&d.uuid))
        .filter(|d| !disks.iter().any(|x| x.parent.as_ref() == Some(&d.uuid)))
        .map(|d| d.uuid.as_str())
        .collect()
}

/// `unregistervm --delete`가 남긴 VM 폴더를 지운다. Windows에서는 전원을 끊은 직후 VM 프로세스가 끝나면서
/// `Logs\VBoxHardening.log`를 늦게 쓰므로 `--delete`가 이 파일과 폴더를 남길 수 있다. 폴더가 남으면 같은 이름의 VM을
/// 다시 만들 때 VirtualBox가 VM 폴더 이름을 바꾸지 못한다. `Logs` 폴더만 남았을 때만 지우고 5초까지 다시 해 본다
fn remove_leftover_logs(dir: &Path) {
    for _ in 0..10 {
        if !dir.exists() || !only_logs(dir) {
            return;
        }
        if std::fs::remove_dir_all(dir).is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// 폴더에 `Logs` 폴더 밖의 것이 없는지
fn only_logs(dir: &Path) -> bool {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .all(|e| e.file_name() == "Logs" && e.path().is_dir())
        })
        .unwrap_or(false)
}

fn parse_version(s: &str) -> Result<(u32, u32), String> {
    let mut parts = s.trim().split(['.', 'r', '_']);
    let n = |p: Option<&str>| p.and_then(|x| x.parse::<u32>().ok());
    match (n(parts.next()), n(parts.next())) {
        (Some(a), Some(b)) => Ok((a, b)),
        _ => Err(format!(
            "Could not read the VirtualBox version: {:?}",
            s.trim()
        )),
    }
}

/// 다른 프로세스가 VM을 잡고 있어 실패했을 때 다시 하기 전에 기다리는 시간
const LOCK_WAIT: Duration = Duration::from_millis(if cfg!(test) { 1 } else { 2000 });

/// VM 프로세스를 끝낸 뒤 상태를 다시 묻는 간격
const KILL_POLL: Duration = Duration::from_millis(if cfg!(test) { 1 } else { 2000 });

/// 다른 프로세스가 VM을 잠시 잡고 있을 때의 VBoxManage 오류인지
fn locked(stderr: &str) -> bool {
    stderr.contains("is already locked") || stderr.contains("VBOX_E_INVALID_OBJECT_STATE")
}

/// VirtualBox에 등록된 디스크 1개
#[derive(Debug, Clone, PartialEq)]
pub struct Disk {
    pub uuid: String,
    /// 차이만 저장하는 디스크이면 그 원본의 UUID
    pub parent: Option<String>,
    /// `created`(정상), `inaccessible`(파일이 없음) 등
    pub state: String,
    pub location: PathBuf,
}

impl Disk {
    /// 파일이 있고 읽을 수 있는 디스크인지. 실행 중인 VM이 읽고 있으면 `locked`로 나온다
    pub fn usable(&self) -> bool {
        self.state == "created" || self.state.starts_with("locked")
    }

    /// 이 디스크가 `dir` 안의 디스크에서 이어진 것(그 디스크 자신이거나 연결 복제의 차이 디스크)인지
    pub fn descends_from(&self, dir: &Path, all: &[Disk]) -> bool {
        let mut d = Some(self);
        // 고리가 있어도 끝나도록 디스크 수만큼만 올라간다
        for _ in 0..=all.len() {
            let Some(x) = d else { return false };
            if x.location.starts_with(dir) {
                return true;
            }
            d = x
                .parent
                .as_ref()
                .and_then(|p| all.iter().find(|y| &y.uuid == p));
        }
        false
    }
}

/// `list hdds`의 출력. 디스크마다 `UUID:`, `Parent UUID:`(없으면 base), `State:`, `Location:` 줄이 있고 빈 줄로 나뉜다
fn parse_disks(s: &str) -> Vec<Disk> {
    s.replace("\r\n", "\n")
        .split("\n\n")
        .filter_map(|block| {
            let field = |name: &str| {
                block
                    .lines()
                    .find_map(|l| l.strip_prefix(name))
                    .map(|v| v.trim().to_string())
            };
            Some(Disk {
                uuid: field("UUID:")?,
                parent: field("Parent UUID:").filter(|p| p != "base"),
                state: field("State:").unwrap_or_default(),
                location: PathBuf::from(field("Location:")?),
            })
        })
        .collect()
}

/// `"이름" {UUID}` 줄들
fn parse_vm_list(s: &str) -> Vec<(String, String)> {
    s.lines()
        .filter_map(|l| {
            let l = l.trim();
            let (name, rest) = l.strip_prefix('"')?.rsplit_once("\" {")?;
            Some((name.to_string(), rest.strip_suffix('}')?.to_string()))
        })
        .collect()
}

/// `키="값"` 줄들. 따옴표가 없는 값도 받는다
fn machine_readable(s: &str) -> HashMap<String, String> {
    s.lines()
        .filter_map(|l| {
            let (k, v) = l.split_once('=')?;
            let k = k.trim().trim_matches('"').to_string();
            let v = v.trim();
            let v = v
                .strip_prefix('"')
                .and_then(|x| x.strip_suffix('"'))
                .unwrap_or(v);
            Some((k, v.to_string()))
        })
        .collect()
}

fn parse_vm_info(s: &str) -> Result<VmInfo, String> {
    let m = machine_readable(s);
    let get = |k: &str| {
        m.get(k).cloned().ok_or(format!(
            "showvminfo has no {k} (VirtualBox may not be able to access the VM files)"
        ))
    };
    // VM 파일에 접근하지 못하면 이름과 UUID만 나온다(베이그런트 `read_state`의 :inaccessible)
    if m.get("name").map(String::as_str) == Some("<inaccessible>") {
        return Ok(VmInfo {
            name: "<inaccessible>".into(),
            uuid: get("UUID")?,
            state: VmState::Other("inaccessible".into()),
            forwards: Vec::new(),
            dir: None,
            cfg: None,
            cpus: None,
            host_only_nets: Vec::new(),
            e1000: Vec::new(),
            disks: Vec::new(),
        });
    }
    let state = match get("VMState")?.as_str() {
        "running" => VmState::Running,
        "poweroff" => VmState::PowerOff,
        "saved" => VmState::Saved,
        "paused" => VmState::Paused,
        "aborted" => VmState::Aborted,
        other => VmState::Other(other.to_string()),
    };
    // NIC1의 규칙: Forwarding(0)="ssh,tcp,,60010,,22"
    let mut forwards = Vec::new();
    let mut keys: Vec<_> = m.keys().filter(|k| k.starts_with("Forwarding(")).collect();
    keys.sort();
    for k in keys {
        let f: Vec<&str> = m[k].split(',').collect();
        if let [name, _proto, host_ip, host_port, _guest_ip, guest_port] = f.as_slice() {
            forwards.push(Forward {
                name: name.to_string(),
                host_ip: host_ip.to_string(),
                host_port: host_port.parse().unwrap_or(0),
                guest_port: guest_port.parse().unwrap_or(0),
            });
        }
    }
    // 값 안의 `\`는 `\\`로 나온다(Windows 경로)
    let cfg = m
        .get("CfgFile")
        .map(|f| PathBuf::from(f.replace("\\\\", "\\")));
    let dir = cfg.as_ref().and_then(|f| f.parent().map(Path::to_path_buf));
    let mut host_only_nets: Vec<String> = m
        .iter()
        .filter(|(k, _)| k.starts_with("hostonly-network"))
        .map(|(_, v)| v.clone())
        .collect();
    host_only_nets.sort();
    // 연결하지 않은 NIC(`nic2="none"`)에는 `nictype2`가 없다
    let mut e1000: Vec<u32> = m
        .iter()
        .filter(|(_, v)| matches!(v.as_str(), "82540EM" | "82543GC" | "82545EM"))
        .filter_map(|(k, _)| {
            k.strip_prefix("nictype")?
                .parse::<u32>()
                .ok()?
                .checked_sub(1)
        })
        .collect();
    e1000.sort();
    Ok(VmInfo {
        name: get("name")?,
        uuid: get("UUID")?,
        state,
        forwards,
        dir,
        cfg,
        cpus: m.get("cpus").and_then(|c| c.parse().ok()),
        host_only_nets,
        e1000,
        disks: m
            .iter()
            .filter(|(k, _)| k.contains("-ImageUUID-"))
            .map(|(_, v)| v.clone())
            .collect(),
    })
}

/// `키: 값` 항목들. 항목은 `Name:` 줄에서 시작한다. 항목 안에도 빈 줄이 있으므로(VirtualBox 7.2의 `list hostonlynets`는
/// `GUID:` 뒤에 빈 줄을 넣는다) 빈 줄로 나누지 않는다. 값에는 공백과 `:`가 들어갈 수 있다
fn blocks(s: &str) -> Vec<HashMap<String, String>> {
    let mut out: Vec<HashMap<String, String>> = Vec::new();
    for l in s.lines() {
        let Some((k, v)) = l.split_once(':') else {
            continue;
        };
        let k = k.trim();
        if k == "Name" || out.is_empty() {
            out.push(HashMap::new());
        }
        if let Some(cur) = out.last_mut() {
            cur.insert(k.to_string(), v.trim().to_string());
        }
    }
    out
}

fn ipv4(m: &HashMap<String, String>, k: &str) -> Option<Ipv4Addr> {
    m.get(k)?.parse().ok()
}

/// /24 대역의 호스트 전용 네트워크 범위: 하한(호스트 주소) `.1`, 상한 `.254`
fn host_only_range(network: Ipv4Addr) -> (String, String) {
    let [a, b, c, _] = network.octets();
    (
        Ipv4Addr::new(a, b, c, 1).to_string(),
        Ipv4Addr::new(a, b, c, 254).to_string(),
    )
}

fn parse_host_only(s: &str, ip_key: &str) -> Vec<HostOnly> {
    blocks(s)
        .into_iter()
        .filter_map(|b| {
            Some(HostOnly {
                name: b.get("Name")?.clone(),
                ip: ipv4(&b, ip_key)?,
                mask: ipv4(&b, "NetworkMask")?,
                upper: ipv4(&b, "UpperIP"),
            })
        })
        .collect()
}

fn parse_bridged(s: &str) -> Vec<Bridged> {
    blocks(s)
        .into_iter()
        .filter_map(|b| {
            Some(Bridged {
                name: b.get("Name")?.clone(),
                ip: ipv4(&b, "IPAddress")?,
                mask: ipv4(&b, "NetworkMask")?,
                up: b.get("Status").map(|x| x != "Down").unwrap_or(true),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_process_of_a_vm() {
        let ps = "42072 /Applications/VirtualBox.app/Contents/MacOS/VBoxHeadless --comment w1-k8s(k8slab-cks) --startvm 29e9ea04-a603 --vrde config\n\
            42101 /Applications/VirtualBox.app/Contents/MacOS/VBoxHeadless --comment cp-k8s(k8slab-cks) --startvm 4c512e9a-2bb9 --vrde config\n\
              913 /Applications/VirtualBox.app/Contents/MacOS/VBoxSVC --auto-shutdown\n\
             5000 grep 29e9ea04-a603\n";
        assert_eq!(vm_pids(ps, "29e9ea04-a603"), [42072]);
        assert_eq!(vm_pids(ps, "4c512e9a-2bb9"), [42101]);
        assert!(vm_pids(ps, "ffffffff").is_empty());
    }

    /// 가짜 VBoxManage(셸 스크립트)로 끝나지 않는 명령을 본다
    #[cfg(unix)]
    #[test]
    fn stops_waiting_for_a_command_that_does_not_respond() {
        use std::os::unix::fs::PermissionsExt;
        let d = std::env::temp_dir().join(format!("k8slab-vbox-limit-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let script = d.join("VBoxManage");
        std::fs::write(
            &script,
            "#!/bin/sh\ncase \"$1\" in\n  hang) sleep 30 ;;\n  big) head -c 300000 /dev/zero | tr '\\0' x; echo oops >&2; exit 3 ;;\n  *) echo \"ran $*\" ;;\nesac\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let vbox = VBoxManage {
            path: script,
            dir: None,
        };
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // 보통의 호출은 그대로다
        let out = vbox.run(&args(&["list", "vms"])).unwrap();
        assert!(out.ok && out.stdout == "ran list vms\n", "{out:?}");
        // 출력이 파이프보다 커도 멈추지 않고 종료 코드와 표준 오류를 읽는다
        let out = vbox
            .run_within(&args(&["big"]), Duration::from_secs(20))
            .unwrap()
            .unwrap();
        assert!(!out.ok && out.stdout.len() == 300_000 && out.stderr == "oops\n");
        // 끝나지 않는 명령은 기다리는 시간이 지나면 끝내고 None이다
        let start = std::time::Instant::now();
        let got = vbox
            .run_within(&args(&["hang", "uuid-1"]), Duration::from_millis(300))
            .unwrap();
        assert!(got.is_none());
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{:?}",
            start.elapsed()
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn finds_disks_that_nothing_uses() {
        let disk = |uuid: &str, parent: &str, folder: &str| {
            format!(
                "UUID:           {uuid}\nParent UUID:    {parent}\nState:          created\nType:           normal (differencing)\nLocation:       /vms/{folder}/{{{uuid}}}.vmdk\n\n"
            )
        };
        // g1은 스냅샷의 디스크, lost는 실행 중 저장이 실패한 뒤 연결이 끊긴 디스크다
        let out = disk("base", "base", "base")
            + &disk("g1", "base", "cp/Snapshots")
            + &disk("lost", "g1", "cp/Snapshots")
            + &disk("w1", "base", "w1/Snapshots")
            + &disk("mine", "base", "cp");
        let disks = parse_disks(&out);
        let cp = Path::new("/vms/cp");
        assert_eq!(lost_disks(&disks, cp, &[]), ["lost"]);
        // 지금 VM에 연결된 디스크, 다른 VM의 디스크, 사용자가 VM 폴더에 둔 디스크는 건드리지 않는다
        assert!(lost_disks(&disks, cp, &["lost".into()]).is_empty());
        assert!(lost_disks(&disks, Path::new("/vms/w1"), &["w1".into()]).is_empty());
        assert!(lost_disks(&disks, Path::new("/vms/none"), &[]).is_empty());
    }

    #[test]
    fn reads_disks_and_finds_linked_clones() {
        let out = "UUID:           d69b\nParent UUID:    base\nState:          created\nType:           normal (base)\n\
            Location:       /vms/k8slab-base/b(k8slab)/disk001.vmdk\nStorage format: VMDK\nCapacity:       51200 MBytes\n\
            Encryption:     disabled\n\nUUID:           c0a7\nParent UUID:    d69b\nState:          created\n\
            Type:           normal (differencing)\nLocation:       /vms/k8slab-base/b(k8slab)/Snapshots/{c0a7}.vmdk\n\n\
            UUID:           b730\nParent UUID:    c0a7\nState:          inaccessible\n\
            Location:       /vms/k8slab-default/cp-k8s(k8slab-default)/Snapshots/{b730}.vmdk\n\n\
            UUID:           a6cc\nParent UUID:    base\nState:          created\nLocation:       /vms/other/disk001.vmdk\n";
        let disks = parse_disks(out);
        assert_eq!(disks.len(), 4);
        assert_eq!(
            (
                disks[0].uuid.as_str(),
                &disks[0].parent,
                disks[0].state.as_str()
            ),
            ("d69b", &None, "created")
        );
        assert_eq!(disks[2].parent.as_deref(), Some("c0a7"));
        assert_eq!(disks[2].state, "inaccessible");
        assert!(disks[0].usable() && !disks[2].usable());
        let running = Disk {
            state: "locked read".into(),
            ..disks[0].clone()
        };
        assert!(running.usable());
        let dir = Path::new("/vms/k8slab-base/b(k8slab)");
        // 기본 VM의 디스크, 그 스냅숏, 연결 복제한 VM의 디스크는 이어져 있고 다른 VM의 디스크는 아니다
        let from: Vec<bool> = disks.iter().map(|d| d.descends_from(dir, &disks)).collect();
        assert_eq!(from, [true, true, true, false]);
        assert!(parse_disks("").is_empty());
    }

    #[test]
    fn prunes_only_old_virtualbox_logs() {
        let d = std::env::temp_dir().join(format!("k8slab-vbox-prune-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let old = std::time::SystemTime::now() - Duration::from_secs(8 * 24 * 3600);
        for (name, age) in [
            ("2026-12-01-01-00-00.000-VBoxHeadless-1.log", Some(old)),
            ("2026-12-15-01-00-00.000-VBoxHeadless-2.log", None),
            ("notes.log", Some(old)),
        ] {
            let p = d.join(name);
            let f = std::fs::File::create(&p).unwrap();
            if let Some(t) = age {
                f.set_modified(t).unwrap();
            }
        }
        prune(&d, LOG_AGE);
        let mut left: Vec<_> = std::fs::read_dir(&d)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(
            left,
            ["2026-12-15-01-00-00.000-VBoxHeadless-2.log", "notes.log"]
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn reads_an_inaccessible_vm() {
        let i = parse_vm_info("name=\"<inaccessible>\"\nUUID=\"u-9\"\n").unwrap();
        assert_eq!((i.uuid.as_str(), i.state.as_str()), ("u-9", "inaccessible"));
    }

    #[test]
    fn reads_version_and_lists() {
        assert_eq!(parse_version("7.2.8r170730\n").unwrap(), (7, 2));
        assert_eq!(parse_version("7.1.10_Ubuntur169112").unwrap(), (7, 1));
        let l = parse_vm_list("\"cp-k8s-1.35.0(github_SysNet4Admin)\" {3f1c-aa}\n\"w1\" {44}\n");
        assert_eq!(
            l[0],
            (
                "cp-k8s-1.35.0(github_SysNet4Admin)".into(),
                "3f1c-aa".into()
            )
        );
        assert_eq!(l.len(), 2);
    }

    #[test]
    fn dhcp_range_needs_an_address_after_the_host() {
        let net = |lower: u8, upper: Option<u8>| HostOnly {
            name: "n".into(),
            ip: Ipv4Addr::new(192, 168, 1, lower),
            mask: Ipv4Addr::new(255, 255, 255, 0),
            upper: upper.map(|u| Ipv4Addr::new(192, 168, 1, u)),
        };
        // DHCP로 줄 주소가 없다. .0~.0(베이그런트와 k8slab 0.2.2가 만든 망)과 .1~.1은 macOS 27.3에서 VM이 켜지지 않았다
        for (l, u) in [(0, 0), (1, 1), (0, 1)] {
            assert!(!net(l, Some(u)).has_dhcp_range(), "{l}-{u}");
        }
        // macOS 27.3에서 VM이 켜진 범위
        for (l, u) in [(1, 254), (0, 254), (1, 2)] {
            assert!(net(l, Some(u)).has_dhcp_range(), "{l}-{u}");
        }
        // Windows 어댑터에는 상한이 없다
        assert!(net(1, None).has_dhcp_range());
    }

    #[test]
    fn reads_vm_info() {
        let s = "name=\"cp-k8s(x)\"\ngroups=\"/g\"\nUUID=\"u-1\"\nVMState=\"poweroff\"\n\
                 Forwarding(0)=\"ssh,tcp,,60010,,22\"\nForwarding(1)=\"web,tcp,127.0.0.1,8080,,80\"\n";
        let i = parse_vm_info(s).unwrap();
        assert_eq!((i.name.as_str(), i.uuid.as_str()), ("cp-k8s(x)", "u-1"));
        assert_eq!(i.state, VmState::PowerOff);
        assert_eq!(i.forwards.len(), 2);
        assert_eq!(i.forwards[0].host_port, 60010);
        assert_eq!(i.forwards[1].host_ip, "127.0.0.1");
        assert_eq!((i.dir.as_ref(), i.cpus), (None, None));
        assert!(i.host_only_nets.is_empty());
        let i = parse_vm_info(&format!(
            "{s}nic2=\"hostonlynetwork\"\nhostonly-network2=\"vagrantnet-vbox1\"\n"
        ))
        .unwrap();
        assert_eq!(i.host_only_nets, ["vagrantnet-vbox1"]);
        assert!(i.e1000.is_empty());
        // 연결하지 않은 NIC에는 종류가 없다. 다른 종류의 NIC는 넣지 않는다
        let nics = |types: &str| parse_vm_info(&format!("{s}{types}")).unwrap().e1000;
        assert_eq!(
            nics("nic1=\"nat\"\nnictype1=\"82540EM\"\nnic2=\"none\"\n"),
            [0]
        );
        assert_eq!(nics("nictype2=\"82540EM\"\nnictype1=\"82540EM\"\n"), [0, 1]);
        assert_eq!(nics("nictype1=\"virtio\"\nnictype2=\"82545EM\"\n"), [1]);
        // 연결을 잃으면 "none"만 나온다
        let disk = |lines: &str| parse_vm_info(&format!("{s}{lines}")).unwrap().disks;
        assert_eq!(
            disk("\"SATA Controller-0-0\"=\"/vms/x.vmdk\"\n\"SATA Controller-ImageUUID-0-0\"=\"u\"\n"),
            ["u"]
        );
        assert!(
            disk("\"SATA Controller-0-0\"=\"none\"\n\"SATA Controller-1-0\"=\"none\"\n").is_empty()
        );
        let i = parse_vm_info(&format!(
            "{s}cpus=2\nCfgFile=\"/vms/cp-k8s(x)/cp-k8s(x).vbox\"\n"
        ))
        .unwrap();
        assert_eq!(i.dir, Some(PathBuf::from("/vms/cp-k8s(x)")));
        assert_eq!(i.cpus, Some(2));
        if cfg!(windows) {
            let w = format!("{s}CfgFile=\"C:\\\\Users\\\\u\\\\VirtualBox VMs\\\\cp\\\\cp.vbox\"\n");
            let i = parse_vm_info(&w).unwrap();
            assert_eq!(i.dir, Some(PathBuf::from(r"C:\Users\u\VirtualBox VMs\cp")));
        }
    }

    #[test]
    fn reads_cpu_hotplug_from_vm_file() {
        let on = "<Hardware>\n      <CPU count=\"2\" hotplug=\"true\">\n        <CpuTree>\n          <Cpu id=\"0\"/>\n";
        assert!(cfg_cpu_hotplug(on));
        assert!(!cfg_cpu_hotplug("<Hardware>\n      <CPU count=\"2\">\n"));
        assert!(!cpu_hotplug(
            &parse_vm_info("name=\"a\"\nUUID=\"u\"\nVMState=\"poweroff\"\n").unwrap()
        ));
    }

    #[test]
    fn removes_a_vm_folder_left_with_only_logs() {
        let base = std::env::temp_dir().join(format!("k8slab-leftover-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (logs_only, with_disk) = (base.join("a"), base.join("b"));
        for d in [&logs_only, &with_disk] {
            std::fs::create_dir_all(d.join("Logs")).unwrap();
            std::fs::write(d.join("Logs").join("VBoxHardening.log"), "x").unwrap();
        }
        std::fs::write(with_disk.join("disk.vmdk"), "x").unwrap();
        remove_leftover_logs(&logs_only);
        remove_leftover_logs(&with_disk);
        remove_leftover_logs(&base.join("none"));
        assert!(!logs_only.exists());
        // VM 파일이 남은 폴더는 건드리지 않는다
        assert!(with_disk.join("Logs").join("VBoxHardening.log").exists());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn edits_the_group_and_extradata_of_a_clone() {
        // VirtualBox 7.2.8이 적은 모양
        let xml = "<Machine uuid=\"{u}\" name=\"x\">\n    <ExtraData>\n      <ExtraDataItem name=\"GUI/HideFromManager\" value=\"true\"/>\n      <ExtraDataItem name=\"GUI/Other\" value=\"1\"/>\n    </ExtraData>\n    <Groups>\n      <Group name=\"/k8slab-base\"/>\n    </Groups>\n  </Machine>\n";
        let key = "GUI/HideFromManager";
        assert_eq!(
            edit_clone_settings(xml, Some("/a&b"), key).unwrap(),
            "<Machine uuid=\"{u}\" name=\"x\">\n    <ExtraData>\n      <ExtraDataItem name=\"GUI/Other\" value=\"1\"/>\n    </ExtraData>\n    <Groups>\n      <Group name=\"/a&amp;b\"/>\n    </Groups>\n  </Machine>\n"
        );
        // 실습에 그룹이 없으면 그룹을 뺀다
        assert_eq!(
            edit_clone_settings(xml, None, key).unwrap(),
            "<Machine uuid=\"{u}\" name=\"x\">\n    <ExtraData>\n      <ExtraDataItem name=\"GUI/Other\" value=\"1\"/>\n    </ExtraData>\n  </Machine>\n"
        );
        // 모르는 모양이면 고치지 않는다
        for bad in [
            "",
            "<Machine/>",
            "<Groups></Groups>",
            "<Groups><Group n",
            &xml.repeat(2),
        ] {
            assert_eq!(edit_clone_settings(bad, Some("/g"), key), None, "{bad}");
        }
    }

    #[test]
    fn reads_networks_with_spaces_in_names() {
        let ifs = "Name:            VirtualBox Host-Only Ethernet Adapter #2\nGUID:            x\n\
                   DHCP:            Disabled\nIPAddress:       192.168.1.1\nNetworkMask:     255.255.255.0\n\
                   IPV6Address:     fe80::1\nStatus:          Up\n\n\
                   Name:            VirtualBox Host-Only Ethernet Adapter\nIPAddress:       192.168.56.1\n\
                   NetworkMask:     255.255.255.0\n";
        let h = parse_host_only(ifs, "IPAddress");
        assert_eq!(h.len(), 2);
        assert_eq!(h[0].name, "VirtualBox Host-Only Ethernet Adapter #2");
        assert_eq!(h[0].ip, Ipv4Addr::new(192, 168, 1, 1));
        // VirtualBox 7.2.8의 실제 출력(GUID 뒤에도 빈 줄이 있다)
        let nets = "Name:            vagrantnet-vbox1\nGUID:            5cab\n\nState:           Enabled\n\
                    NetworkMask:     255.255.255.0\nLowerIP:         192.168.1.0\nUpperIP:         192.168.1.0\n\
                    VBoxNetworkName: hostonly-vagrantnet-vbox1\n\nName:            vagrantnet-vbox2\nGUID:            424c\n\n\
                    State:           Enabled\nNetworkMask:     255.255.255.0\nLowerIP:         192.168.56.0\n";
        let n = parse_host_only(nets, "LowerIP");
        assert_eq!(n.len(), 2);
        assert_eq!(
            (n[0].name.as_str(), n[0].ip),
            ("vagrantnet-vbox1", Ipv4Addr::new(192, 168, 1, 0))
        );
        assert_eq!(n[0].upper, Some(Ipv4Addr::new(192, 168, 1, 0)));
        assert_eq!(n[1].ip, Ipv4Addr::new(192, 168, 56, 0));
        assert_eq!((n[1].upper, h[0].upper), (None, None));
        let br = "Name:            en0: Wi-Fi\nIPAddress:       10.0.0.5\nNetworkMask:     255.255.255.0\nStatus:          Up\n\n\
                  Name:            en1\nIPAddress:       0.0.0.0\nNetworkMask:     0.0.0.0\nStatus:          Down\n";
        let b = parse_bridged(br);
        assert_eq!(b[0].name, "en0: Wi-Fi");
        assert!(b[0].up && !b[1].up);
    }
}
