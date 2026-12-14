use clap::{Parser, Subcommand};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use k8slab::{
    boxes, default_lab, guest, lab, manage, progress, ssh, sshcmd, up, vagrantfile, vbox,
};

/// 강의와 책의 실습 폴더를 읽어 VirtualBox에 쿠버네티스 실습 환경을 만듭니다(베이그런트 없이).
#[derive(Parser)]
#[command(name = "k8slab", version, disable_version_flag = true)]
struct Cli {
    // clap의 기본은 -V다. 베이그런트와 같은 -v를 사용한다
    /// Print version
    #[arg(short = 'v', long = "version", action = clap::ArgAction::Version)]
    _version: Option<bool>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// 이 폴더의 k8slabfile(없으면 Vagrantfile)대로 VM을 만들어 부팅하고 처음 1번 프로비저닝합니다
    ///
    /// 설정 파일이 없는 폴더에서는 기본 실습(검증된 최신 쿠버네티스 4노드)을 만들지 묻습니다.
    /// `k8slab up default`도 같습니다.
    Up {
        /// 올릴 노드 이름. 생략하면 모두
        names: Vec<String>,
        /// 프로비저닝하지 않습니다
        #[arg(long)]
        no_provision: bool,
        /// 기본 실습 폴더의 파일을 확인된 최신 구성으로 바꾼 뒤 만듭니다(VM이 없을 때). 워커 수는 그대로 둡니다
        #[arg(long)]
        update: bool,
    },
    /// 기본 실습의 k8slabfile과 스크립트를 이 폴더에 만듭니다. VM은 만들지 않습니다
    Init,
    /// VM을 종료합니다. 정상 종료를 60초 기다린 뒤에도 켜져 있으면 전원을 끊습니다
    Halt {
        /// 종료할 노드 이름. 생략하면 모두
        names: Vec<String>,
        /// 정상 종료를 기다리지 않고 바로 전원을 끊습니다
        #[arg(short, long)]
        force: bool,
    },
    /// VM과 디스크를 지웁니다
    Destroy {
        /// 지울 노드 이름. 생략하면 모두
        names: Vec<String>,
        /// 묻지 않고 지웁니다
        #[arg(short, long)]
        force: bool,
    },
    /// VM 상태를 보여 줍니다
    Status {
        /// 노드 이름. 생략하면 모두
        names: Vec<String>,
    },
    /// VM에 SSH로 접속합니다. 시스템의 ssh 클라이언트를 사용합니다
    Ssh {
        /// 노드 이름. 노드가 1대면 생략할 수 있습니다
        name: Option<String>,
        /// 이 명령만 실행하고 그 종료 코드로 끝납니다
        #[arg(short, long)]
        command: Option<String>,
    },
    /// VM 스냅숏
    #[command(subcommand)]
    Snapshot(Snap),
    /// Vagrantfile을 k8slabfile로 바꿉니다
    Convert {
        /// 실습 폴더. 이 폴더의 Vagrantfile을 읽고 같은 폴더의 k8slabfile을 작성하거나 비교합니다
        #[arg(default_value = ".")]
        dir: PathBuf,
        /// 이미 있는 k8slabfile을 덮어씁니다
        #[arg(long, conflicts_with = "check")]
        force: bool,
        /// 파일을 작성하지 않고 k8slabfile과 Vagrantfile이 같은 실습 환경을 만드는지 확인합니다.
        /// 같으면 0, 다르면 1, 읽거나 바꾸지 못하면 2로 끝납니다
        #[arg(long)]
        check: bool,
    },
    /// Vagrantfile 해석 결과를 JSON으로 보여 줍니다(해석기 확인용, k8slabfile은 읽지 않습니다)
    Plan {
        /// Vagrantfile 경로
        #[arg(short, long, default_value = "Vagrantfile")]
        file: PathBuf,
        /// `uname -m` 값(arm64, x86_64). 생략하면 이 컴퓨터의 값
        #[arg(long)]
        arch: Option<String>,
    },
}

#[derive(Subcommand)]
enum Snap {
    /// 스냅숏을 만듭니다. VM 이름을 생략하면 모든 VM에 같은 이름으로 만듭니다
    Save {
        /// [VM] <스냅숏 이름>
        #[arg(num_args = 1..=2, required = true)]
        args: Vec<String>,
        /// 같은 이름의 스냅숏이 있으면 지우고 다시 만듭니다
        #[arg(short, long)]
        force: bool,
    },
    /// 스냅숏으로 되돌리고 다시 시작합니다
    Restore {
        /// [VM] <스냅숏 이름>
        #[arg(num_args = 1..=2, required = true)]
        args: Vec<String>,
        /// 프로비저닝하지 않습니다
        #[arg(long)]
        no_provision: bool,
        /// 되돌린 뒤 시작하지 않습니다
        #[arg(long)]
        no_start: bool,
    },
    /// 스냅숏 목록
    List {
        /// 노드 이름. 생략하면 모두
        names: Vec<String>,
    },
}

/// 오류를 알리고 실패로 끝낸다
fn done(r: Result<(), String>) -> ExitCode {
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// 현재 폴더의 실습 환경을 다루는 명령
fn with_lab<T>(
    f: impl FnOnce(&up::Env<vbox::VBoxManage>, &Path, &lab::Lab) -> Result<T, String>,
) -> Result<T, String> {
    supported()?;
    let dir = cwd()?;
    let lab = up::load_lab(&dir)?;
    f(&env()?, &dir, &lab)
}

fn supported() -> Result<(), String> {
    if cfg!(any(target_os = "macos", windows)) {
        Ok(())
    } else {
        Err("k8slab은 Windows와 macOS에서만 VM을 다룹니다".into())
    }
}

fn cwd() -> Result<PathBuf, String> {
    std::env::current_dir().map_err(|e| format!("현재 폴더를 읽지 못했습니다: {e}"))
}

/// `up`. 설정 파일이 없는 폴더에서 이름 없이(또는 `default`로) 실행하면 기본 실습을 만들어 시작한다. 설정 파일이 있으면
/// `default`도 노드 이름이다(define이 없는 Vagrantfile의 노드)
fn up_cmd(names: Vec<String>, no_provision: bool, update: bool) -> Result<(), String> {
    let cwd = cwd()?;
    let default = names.is_empty() || names == ["default"];
    if up::has_lab(&cwd) || !default {
        return with_lab(|e, d, l| {
            let fresh = latest(e, d, l, update)?;
            up::up(
                e,
                d,
                fresh.as_ref().unwrap_or(l),
                &up::Options {
                    names,
                    no_provision,
                },
            )
        });
    }
    supported()?;
    // VirtualBox가 없으면 파일을 만들기 전에 알린다
    let env = env()?;
    let place = default_lab::place_here(&cwd)?;
    let existing = matches!(place, default_lab::Place::Existing(_));
    let dir = default_lab::for_up(place, default_lab::URL, &ask_create, &cwd)?;
    println!();
    let r = up::load_lab(&dir).and_then(|lab| {
        // 방금 만든 실습은 이미 최신 구성이다
        let fresh = match existing {
            true => latest(&env, &dir, &lab, update)?,
            false => None,
        };
        up::up(
            &env,
            &dir,
            fresh.as_ref().unwrap_or(&lab),
            &up::Options {
                names: Vec::new(),
                no_provision,
            },
        )
    });
    if let Some(rel) = below(&dir, &cwd) {
        println!("\n다음 명령(status, ssh, halt, destroy)은 이 폴더에서 실행하세요.\n  cd {rel}");
    }
    r
}

/// 기본 실습 폴더에서 VM을 새로 만들기 전에 확인된 최신 구성과 비교한다(`default_lab::check_latest`). VM이 1대라도 있으면
/// 묻지 않는다. 파일을 바꿨으면 다시 읽은 실습을 돌려준다
fn latest(
    env: &up::Env<vbox::VBoxManage>,
    dir: &Path,
    lab: &lab::Lab,
    update: bool,
) -> Result<Option<lab::Lab>, String> {
    if lab.group.as_deref() != Some(default_lab::GROUP) {
        return match update {
            true => Err("--update는 기본 실습 폴더에서만 사용할 수 있습니다".into()),
            false => Ok(None),
        };
    }
    let state = k8slab::state::State::load(dir)?;
    for node in &lab.nodes {
        if up::existing_vm(env, &state, node)?.is_some() {
            return match update {
                true => Err(
                    "VM이 있어 구성을 바꾸지 않았습니다. k8slab destroy -f를 실행한 뒤 다시 실행하세요".into(),
                ),
                false => Ok(None),
            };
        }
    }
    if default_lab::check_latest(dir, default_lab::URL, update, &ask_once)? {
        up::load_lab(dir).map(Some)
    } else {
        Ok(None)
    }
}

fn init() -> Result<(), String> {
    let cwd = cwd()?;
    if up::has_lab(&cwd) {
        return Err("이 폴더에 이미 k8slabfile이나 Vagrantfile이 있습니다".into());
    }
    let place = default_lab::place_here(&cwd)?;
    let (dir, t) = default_lab::for_init(place, default_lab::URL, &ask_create, &cwd)?;
    if let Some(e) = &t.fallback {
        println!("최신 구성을 받지 못해 k8slab에 들어 있는 구성을 사용합니다.\n  ({e})\n");
    }
    println!("기본 실습 파일을 만들었습니다: {}", dir.display());
    for (name, _) in &t.files {
        println!("  {name}");
    }
    println!("\n시작하려면 아래를 실행하세요.");
    if let Some(rel) = below(&dir, &cwd) {
        println!("  cd {rel}");
    }
    println!("  k8slab up");
    Ok(())
}

/// `cwd`와 다른 폴더이면 `cd`에 넘길 경로
fn below(dir: &Path, cwd: &Path) -> Option<String> {
    (dir != cwd).then(|| dir.strip_prefix(cwd).unwrap_or(dir).display().to_string())
}

/// 기본 실습을 만들지 묻는다. 엉뚱한 폴더에서 실수로 실행해도 만들지 않도록 기본은 아니오다
fn ask_create(notice: &str, question: &str) -> Result<bool, String> {
    use std::io::IsTerminal;
    println!("{notice}\n");
    if !std::io::stdin().is_terminal() {
        return Err("입력이 터미널이 아니라 만들지 않았습니다. 빈 폴더에서 k8slab init을 실행한 뒤 k8slab up을 실행하세요".into());
    }
    yes(question)
}

/// 이미 만든 기본 실습을 최신 구성으로 바꿀지 묻는다. 입력이 터미널이 아니면 안내만 보여 준다
fn ask_once(notice: &str, question: &str) -> Result<Option<bool>, String> {
    use std::io::IsTerminal;
    println!("{notice}\n");
    if !std::io::stdin().is_terminal() {
        return Ok(None);
    }
    yes(question).map(Some)
}

/// `[y/N]`으로 묻는다. 기본은 아니오다
fn yes(question: &str) -> Result<bool, String> {
    use std::io::Write;
    print!("{question} [y/N] ");
    let _ = std::io::stdout().flush();
    let mut a = String::new();
    std::io::stdin()
        .read_line(&mut a)
        .map_err(|e| format!("입력을 읽지 못했습니다: {e}"))?;
    Ok(matches!(a.trim(), "y" | "Y" | "yes" | "YES"))
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Up {
            names,
            no_provision,
            update,
        } => done(up_cmd(names, no_provision, update)),
        Cmd::Init => done(init()),
        Cmd::Halt { names, force } => {
            done(with_lab(|e, d, l| manage::halt(e, d, l, &names, force)))
        }
        Cmd::Destroy { names, force } => {
            match with_lab(|e, d, l| manage::destroy(e, d, l, &names, force)) {
                // 베이그런트처럼 모두 거절하면 1, 일부만 거절하면 2
                Ok(a) if a.asked > 0 && a.declined == a.asked => ExitCode::from(1),
                Ok(a) if a.declined > 0 => ExitCode::from(2),
                r => done(r.map(|_| ())),
            }
        }
        Cmd::Status { names } => {
            done(with_lab(|e, d, l| manage::status(e, d, l, &names)).map(|s| print!("{s}")))
        }
        Cmd::Snapshot(Snap::Save { args, force }) => done(with_lab(|e, d, l| {
            manage::snapshot_save(e, d, l, &args, force)
        })),
        Cmd::Snapshot(Snap::Restore {
            args,
            no_provision,
            no_start,
        }) => done(with_lab(|e, d, l| {
            manage::snapshot_restore(e, d, l, &args, no_provision, !no_start)
        })),
        Cmd::Snapshot(Snap::List { names }) => {
            done(with_lab(|e, d, l| manage::snapshot_list(e, d, l, &names)).map(|s| print!("{s}")))
        }
        Cmd::Ssh { name, command } => {
            match with_lab(|e, d, l| ssh_run(e, d, l, name.as_deref(), command.as_deref())) {
                // 원격 명령의 종료 코드로 끝난다(베이그런트 `ssh -c`)
                Ok(code) => ExitCode::from(u8::try_from(code).unwrap_or(255)),
                // k8slab 자신의 오류(VM이 없음, 실행 중이 아님 등)는 베이그런트처럼 1이다. 255는 ssh의 오류다
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            }
        }
        Cmd::Convert { dir, force, check } => {
            if dir.is_file() {
                eprintln!("폴더를 지정하세요(파일을 지정했습니다): {}", dir.display());
                return if check {
                    ExitCode::from(2)
                } else {
                    ExitCode::FAILURE
                };
            }
            if check {
                convert_check(&dir)
            } else {
                match convert(&dir, force) {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(e) => {
                        eprintln!("{e}");
                        ExitCode::FAILURE
                    }
                }
            }
        }
        Cmd::Plan { file, arch } => plan(&file, arch),
    }
}

/// 폴더의 Vagrantfile을 읽어 모델로 바꾼다. 알릴 내용(아키텍처마다 다른 값을 어떻게 정했는지)도 돌려준다.
fn lab_from_vagrantfile(dir: &Path) -> Result<(lab::Lab, Vec<String>), String> {
    let path = dir.join("Vagrantfile");
    let src = read(&path)?;
    lab::from_vagrantfile(&src).map_err(|e| format!("{}: {e}", path.display()))
}

fn print_notes(notes: &[String]) {
    for n in notes {
        eprintln!("알림: {n}");
    }
}

fn convert(dir: &Path, force: bool) -> Result<(), String> {
    let out = dir.join("k8slabfile");
    if out.exists() && !force {
        return Err(format!(
            "{}이 이미 있습니다. 덮어쓰려면 --force를 붙이세요",
            out.display()
        ));
    }
    let path = dir.join("Vagrantfile");
    let (text, notes) =
        lab::convert(&read(&path)?).map_err(|e| format!("{}: {e}", path.display()))?;
    print_notes(&notes);
    let nodes = lab::parse(&text)?.nodes.len();
    std::fs::write(&out, text).map_err(|e| format!("{} 저장 실패: {e}", out.display()))?;
    println!("{}을 만들었습니다(노드 {nodes}개)", out.display());
    Ok(())
}

fn convert_check(dir: &Path) -> ExitCode {
    let load = || -> Result<(lab::Lab, lab::Lab, Vec<String>), String> {
        let (want, notes) = lab_from_vagrantfile(dir)?;
        let path = dir.join("k8slabfile");
        let got = lab::parse(&read(&path)?).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok((got, want, notes))
    };
    match load() {
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(2)
        }
        Ok((got, want, notes)) => match lab::first_diff("k8slabfile", &got, "Vagrantfile", &want) {
            Some(d) => {
                print_notes(&notes);
                println!("다릅니다. {d}");
                ExitCode::from(1)
            }
            None => {
                println!("같습니다(노드 {}개)", got.nodes.len());
                ExitCode::SUCCESS
            }
        },
    }
}

fn plan(file: &Path, arch: Option<String>) -> ExitCode {
    let src = match read(file) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let arch = arch.unwrap_or_else(|| vagrantfile::host_arch().to_string());
    match vagrantfile::plan(&src, &arch) {
        Ok(p) => {
            println!("{}", serde_json::to_string_pretty(&p).unwrap());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{}: {e}", file.display());
            ExitCode::FAILURE
        }
    }
}

/// 실제 VirtualBox와 SSH를 사용하는 실행 환경
fn env() -> Result<up::Env<vbox::VBoxManage>, String> {
    let hypervisor = hypervisor_present();
    let keepalive = if hypervisor {
        ssh::KEEPALIVE_MAX_HYPERVISOR
    } else {
        ssh::KEEPALIVE_MAX
    };
    Ok(up::Env {
        vbox: vbox::Vbox {
            runner: vbox::VBoxManage::find()?,
        },
        box_roots: boxes::roots(),
        arch: boxes::host_arch(),
        host_only_net: cfg!(target_os = "macos"),
        // 다른 프로그램이 듣고 있거나(접속됨) Windows가 예약해 둔 포트(묶을 수 없음)면 사용 중이다. 묶기만 하고 듣지(listen)
        // 않는다. 들으면 Windows 방화벽이 k8slab.exe의 통신을 허용할지 묻는 창을 띄운다
        port_busy: Box::new(|p| {
            let connect = std::net::TcpStream::connect_timeout(
                &std::net::SocketAddr::from(([127, 0, 0, 1], p)),
                std::time::Duration::from_millis(300),
            )
            .is_ok();
            connect || !can_bind(p)
        }),
        wait_ssh: Box::new(|p, limit, alive| ssh::wait_login(p, limit, alive)),
        connect: Box::new(move |p| {
            Ok(Box::new(ssh::Session::connect(p, keepalive)?) as Box<dyn guest::Remote>)
        }),
        ui: Box::new(progress::Progress::stdout(
            boxes::data_dir().map(|d| d.join("timings.json")),
        )),
        now: Box::new(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0)
        }),
        graceful_halt: std::time::Duration::from_secs(60),
        new_uuid: Box::new(new_uuid),
        hypervisor,
        host_settings: Box::new(host_settings),
        ask_continue: Box::new(|msg| {
            use std::io::{IsTerminal, Write};
            println!("{msg}");
            println!();
            if !std::io::stdin().is_terminal() {
                println!(
                    "입력이 터미널이 아니라 묻지 않고 진행합니다.
"
                );
                return true;
            }
            print!("그대로 진행하시겠습니까? [Y/n] ");
            let _ = std::io::stdout().flush();
            let mut a = String::new();
            let _ = std::io::stdin().read_line(&mut a);
            println!();
            !matches!(a.trim(), "n" | "N" | "no" | "NO")
        }),
        confirm: Box::new(|q| {
            use std::io::{IsTerminal, Write};
            if !std::io::stdin().is_terminal() {
                return Err(
                    "묻지 않고 지우려면 --force(-f)를 붙이세요(입력이 터미널이 아닙니다)".into(),
                );
            }
            print!("{q}");
            let _ = std::io::stdout().flush();
            let mut a = String::new();
            std::io::stdin()
                .read_line(&mut a)
                .map_err(|e| format!("입력을 읽지 못했습니다: {e}"))?;
            Ok(matches!(a.trim(), "y" | "Y" | "yes" | "YES"))
        }),
    })
}

/// Windows 하이퍼바이저(Hyper-V, 가상 머신 플랫폼, WSL2, 메모리 무결성 등)가 켜져 있는지. 켜져 있으면 Windows도 그 위에서
/// 돌아 CPUID의 하이퍼바이저 비트(leaf 1, ECX 31번)가 1이다(`Win32_ComputerSystem.HypervisorPresent`와 같다)
#[cfg(all(windows, target_arch = "x86_64"))]
fn hypervisor_present() -> bool {
    // Rust 버전에 따라 `__cpuid`가 unsafe가 아닐 수 있다. x86_64는 모두 CPUID를 지원한다
    #[allow(unused_unsafe)]
    let ecx = unsafe { std::arch::x86_64::__cpuid(1) }.ecx;
    ecx >> 31 & 1 == 1
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn hypervisor_present() -> bool {
    false
}

/// Windows 하이퍼바이저를 켜는 설정을 PowerShell로 읽는다(`up::HOST_SETTINGS`). 하이퍼바이저가 켜져 있을 때만 부른다.
/// 읽지 못하면 빈 목록이다
#[cfg(windows)]
fn host_settings() -> Vec<(&'static str, bool)> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    // 스크립트는 표준 입력으로 보낸다. 명령줄로 보내면 따옴표가 Windows 인자 규칙에 걸린다
    let child = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else {
        return Vec::new();
    };
    if let Some(mut i) = child.stdin.take() {
        let _ = i.write_all(up::HOST_SETTINGS_PS.as_bytes());
    }
    match child.wait_with_output() {
        Ok(o) => up::parse_host_settings(&String::from_utf8_lossy(&o.stdout)),
        Err(_) => Vec::new(),
    }
}

#[cfg(not(windows))]
fn host_settings() -> Vec<(&'static str, bool)> {
    Vec::new()
}

/// VirtualBox가 포워딩에 사용할 `0.0.0.0:<포트>`에 묶을 수 있는지. Windows가 Hyper-V, WSL2, Docker용으로 예약해 둔 포트는
/// 아무도 듣지 않아도 묶을 수 없다
/// VirtualBox NAT처럼 SO_REUSEADDR을 켜고 묶는다(Windows 제외). 켜지 않으면 VM이 꺼질 때 VirtualBox가 먼저 닫은 연결의
/// TIME_WAIT(약 30초)를 사용 중으로 보아 `halt` 직후 `up`에서 SSH 포트를 다른 번호로 바꾼다(VirtualBox는 그 포트로 시작한다).
/// 다른 프로그램이 듣는 포트는 그대로 묶지 못한다. Windows의 SO_REUSEADDR은 듣는 포트도 묶게 하므로 켜지 않는다(Windows는
/// TIME_WAIT가 묶기를 막지 않는다)
fn can_bind(port: u16) -> bool {
    use socket2::{Domain, Socket, Type};
    let addr = std::net::SocketAddr::from(([0, 0, 0, 0], port));
    Socket::new(Domain::IPV4, Type::STREAM, None)
        .and_then(|s| {
            #[cfg(not(windows))]
            s.set_reuse_address(true)?;
            s.bind(&addr.into())
        })
        .is_ok()
}

/// 새 VM의 UUID(버전 4 형식). 시각, 프로세스 번호, VM 이름의 SHA-256에서 만든다
fn new_uuid(name: &str) -> String {
    use sha2::{Digest, Sha256};
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut b: Vec<u8> =
        Sha256::digest(format!("{nanos}-{}-{name}", std::process::id()))[..16].to_vec();
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

/// `ssh`: 노드를 정하고 VM에 k8slab의 키를 넣은 뒤 시스템 ssh를 실행한다. 출력에 k8slab의 문구를 섞지 않는다(자동화 스크립트가
/// `ssh -c`의 출력을 그대로 읽는다)
fn ssh_run(
    env: &up::Env<vbox::VBoxManage>,
    dir: &Path,
    lab: &lab::Lab,
    name: Option<&str>,
    command: Option<&str>,
) -> Result<i32, String> {
    let node = match name {
        Some(n) => up::select(lab, &[n.to_string()])?[0],
        None if lab.nodes.len() == 1 => &lab.nodes[0],
        None => {
            let all: Vec<_> = lab.nodes.iter().map(|n| n.name.as_str()).collect();
            return Err(format!(
                "노드가 여러 대라 이름을 지정해야 합니다(있는 노드: {})",
                all.join(", ")
            ));
        }
    };
    let state = k8slab::state::State::load(dir)?;
    let info = up::existing_vm(env, &state, node)?
        .ok_or_else(|| format!("{}: VM이 없습니다. 먼저 k8slab up을 실행하세요", node.name))?;
    if info.state != vbox::VmState::Running {
        return Err(format!(
            "{}: VM이 실행 중이 아닙니다({}). 먼저 k8slab up을 실행하세요",
            node.name,
            info.state.as_str()
        ));
    }
    let port =
        up::ssh_port_of(&info).ok_or_else(|| format!("{}: SSH 포트 규칙이 없습니다", node.name))?;
    let key = sshcmd::key_path()?;
    let public = sshcmd::ensure_key(&key)?;
    sshcmd::install_key(&mut *(env.connect)(port)?, &public)?;
    sshcmd::run(port, &key, command)
}

fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("{} 읽기 실패: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::{can_bind, Cli};
    use clap::{error::ErrorKind, CommandFactory, Parser};
    use std::io::Read;
    use std::net::{TcpListener, TcpStream};

    #[test]
    fn version_flag_is_lowercase() {
        Cli::command().debug_assert();
        let kind = |flag| Cli::try_parse_from(["k8slab", flag]).err().unwrap().kind();
        assert_eq!(kind("-v"), ErrorKind::DisplayVersion);
        assert_eq!(kind("--version"), ErrorKind::DisplayVersion);
        assert_eq!(kind("-V"), ErrorKind::UnknownArgument);
    }

    /// 듣는 쪽이 먼저 닫아 그 포트에 TIME_WAIT를 남긴다(VM이 꺼질 때 VirtualBox NAT 쪽과 같다)
    fn port_in_time_wait() -> u16 {
        let l = TcpListener::bind("0.0.0.0:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let (a, _) = l.accept().unwrap();
        drop(a);
        let _ = c.read(&mut [0u8; 1]);
        drop(c);
        drop(l);
        port
    }

    #[test]
    fn time_wait_port_is_free() {
        assert!(can_bind(port_in_time_wait()));
    }

    #[test]
    fn listening_port_is_taken() {
        let l = TcpListener::bind("0.0.0.0:0").unwrap();
        assert!(!can_bind(l.local_addr().unwrap().port()));
    }
}
