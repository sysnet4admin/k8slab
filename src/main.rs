use clap::{Parser, Subcommand};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use k8slab::{
    boxes, default_lab, guest, lab, manage, progress, ssh, sshcmd, up, vagrantfile, vbox,
};

/// Build Kubernetes labs on VirtualBox from the lab folders of lectures and books, without Vagrant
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
    /// Create and boot VMs from this folder's k8slabfile (or Vagrantfile); provision on the first boot
    ///
    /// In a folder without a config file, asks whether to create the default lab (4 nodes with the latest verified
    /// Kubernetes). `k8slab up default` does the same. `k8slab up cks`, `k8slab up ckad` and `k8slab up cka` create
    /// the practice labs for those exams.
    Up {
        /// Nodes to bring up (default: all). In a folder without a config file: the lab to create
        names: Vec<String>,
        /// Skip provisioning
        #[arg(long)]
        no_provision: bool,
        /// Default and exam labs: switch to the latest verified configuration, then create the VMs
        #[arg(long)]
        update: bool,
    },
    /// Write a lab's k8slabfile and scripts to this folder without creating VMs
    Init {
        /// Lab to write: default, cks, ckad or cka
        #[arg(default_value = default_lab::DEFAULT)]
        lab: String,
    },
    /// Shut down the VMs, powering off any VM still running after 60 seconds of graceful shutdown
    Halt {
        /// Nodes to shut down (default: all)
        names: Vec<String>,
        /// Power off right away without a graceful shutdown
        #[arg(short, long)]
        force: bool,
    },
    /// Delete the VMs and their disks
    Destroy {
        /// Nodes to delete (default: all)
        names: Vec<String>,
        /// Delete without asking
        #[arg(short, long)]
        force: bool,
    },
    /// Show the state of the VMs
    Status {
        /// Nodes to show (default: all)
        names: Vec<String>,
    },
    /// Connect to a VM over SSH with the system ssh client
    Ssh {
        /// Node name (optional when the lab has only 1 node)
        name: Option<String>,
        /// Run only this command and exit with its exit code
        #[arg(short, long)]
        command: Option<String>,
    },
    /// Manage VM snapshots
    #[command(subcommand)]
    Snapshot(Snap),
    /// Convert a Vagrantfile to a k8slabfile
    Convert {
        /// Lab folder. Reads its Vagrantfile and writes or checks the k8slabfile in the same folder
        #[arg(default_value = ".")]
        dir: PathBuf,
        /// Overwrite an existing k8slabfile
        #[arg(long, conflicts_with = "check")]
        force: bool,
        /// Check, without writing any file, that the k8slabfile and the Vagrantfile build the same lab.
        /// Exits with 0 if they match, 1 if they differ, and 2 if either cannot be read or converted
        #[arg(long)]
        check: bool,
    },
    /// Print the parsed Vagrantfile as JSON (for checking the parser; does not read the k8slabfile)
    Plan {
        /// Path to the Vagrantfile
        #[arg(short, long, default_value = "Vagrantfile")]
        file: PathBuf,
        /// Value of `uname -m` (arm64, x86_64). Defaults to this computer's value
        #[arg(long)]
        arch: Option<String>,
    },
}

#[derive(Subcommand)]
enum Snap {
    /// Save a snapshot. Without a VM name, saves one with the same name on every VM
    Save {
        /// [VM] <snapshot name>
        #[arg(num_args = 1..=2, required = true)]
        args: Vec<String>,
        /// Replace a snapshot with the same name
        #[arg(short, long)]
        force: bool,
    },
    /// Restore a snapshot and start the VMs again
    Restore {
        /// [VM] <snapshot name>
        #[arg(num_args = 1..=2, required = true)]
        args: Vec<String>,
        /// Skip provisioning
        #[arg(long)]
        no_provision: bool,
        /// Do not start the VMs after restoring
        #[arg(long)]
        no_start: bool,
    },
    /// List snapshots
    List {
        /// Nodes to list (default: all)
        names: Vec<String>,
    },
}

/// 오류를 알리고 실패로 끝낸다
fn done(r: Result<(), String>) -> ExitCode {
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{}", sentence(&e));
            ExitCode::FAILURE
        }
    }
}

/// 끝에서 보여 줄 오류. 안쪽 오류는 다른 문구에 끼워 넣도록 소문자로 시작하므로 첫 글자만 대문자로 바꾼다. `w1-k8s: ...`처럼 이름으로
/// 시작하면 그대로 둔다
fn sentence(e: &str) -> String {
    if e.split_whitespace()
        .next()
        .is_some_and(|w| w.ends_with(':'))
    {
        return e.to_string();
    }
    let mut c = e.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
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
        Err("k8slab manages VMs only on Windows and macOS.".into())
    }
}

fn cwd() -> Result<PathBuf, String> {
    std::env::current_dir().map_err(|e| format!("failed to read the current folder: {e}"))
}

/// `up`. 설정 파일이 없는 폴더에서 이름 없이 실행하면 기본 실습을, 실습 이름 1개(`default`, `cks` 등)를 주면 그 실습을 받아
/// 만들어 시작한다. 설정 파일이 있으면 이름은 모두 노드 이름이다(`default`는 define이 없는 Vagrantfile의 노드)
fn up_cmd(names: Vec<String>, no_provision: bool, update: bool) -> Result<(), String> {
    let cwd = cwd()?;
    let lab_name = match names.as_slice() {
        [] => Some(default_lab::DEFAULT),
        [n] if default_lab::is_name(n) => Some(n.as_str()),
        _ => None,
    };
    let Some(lab_name) = lab_name.filter(|_| !up::has_lab(&cwd)) else {
        return with_lab(|e, d, l| {
            let names = node_names(names, l);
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
    };
    supported()?;
    // VirtualBox가 없으면 파일을 만들기 전에 알린다
    let env = env()?;
    let place = default_lab::place_here(&cwd, lab_name)?;
    let existing = matches!(place, default_lab::Place::Existing(_));
    let ask = |notice: &str, question: &str| ask_create(lab_name, notice, question);
    let dir = default_lab::for_up(place, default_lab::BASE, lab_name, &ask, &cwd)
        .map_err(|e| no_lab_here(&cwd, &names, e))?;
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
        println!("\nRun later commands (status, ssh, halt, destroy) in this folder:\n  cd {rel}");
    }
    r
}

/// 받아서 만든 실습의 폴더에서 그 실습의 이름을 주면(`k8slab-cks` 폴더에서 `k8slab up cks`) 모든 노드로 본다. 처음 만들 때의
/// 명령을 그 폴더에서 다시 실행해도 되게 하기 위해서다. 같은 이름의 노드가 있으면 노드 이름이다
fn node_names(names: Vec<String>, lab: &lab::Lab) -> Vec<String> {
    match names.as_slice() {
        [n] if default_lab::name_of(lab) == Some(n) && lab.nodes.iter().all(|x| &x.name != n) => {
            Vec::new()
        }
        _ => names,
    }
}

/// 실습 이름을 주었는데 그런 실습을 받지 못했으면 노드 이름을 준 것일 수 있으므로 설정 파일이 없다는 것도 함께 알린다
fn no_lab_here(cwd: &Path, names: &[String], e: String) -> String {
    match names.is_empty() || !e.starts_with("could not download a lab named") {
        true => e,
        false => format!(
            "No k8slabfile or Vagrantfile in {}, and {e} Run this command in a lab folder or name one of the labs.",
            cwd.display()
        ),
    }
}

/// 받아서 만든 실습의 폴더에서 VM을 새로 만들기 전에 확인된 최신 구성과 비교한다(`default_lab::check_latest`). VM이 1대라도
/// 있으면 묻지 않는다. 파일을 바꿨으면 다시 읽은 실습을 돌려준다
fn latest(
    env: &up::Env<vbox::VBoxManage>,
    dir: &Path,
    lab: &lab::Lab,
    update: bool,
) -> Result<Option<lab::Lab>, String> {
    let Some(name) = default_lab::name_of(lab) else {
        return match update {
            true => Err("`--update` works only in the folder of a default or exam lab.".into()),
            false => Ok(None),
        };
    };
    let state = k8slab::state::State::load(dir)?;
    for node in &lab.nodes {
        if up::existing_vm(env, &state, node)?.is_some() {
            return match update {
                true => Err(
                    "Did not change the configuration because VMs exist. Run `k8slab destroy -f`, \
                             then run `k8slab up --update` again."
                        .into(),
                ),
                false => Ok(None),
            };
        }
    }
    let url = default_lab::url(default_lab::BASE, name);
    if default_lab::check_latest(dir, &url, update, &ask_once)? {
        up::load_lab(dir).map(Some)
    } else {
        Ok(None)
    }
}

fn init(lab: &str) -> Result<(), String> {
    let cwd = cwd()?;
    if up::has_lab(&cwd) {
        return Err("This folder already has a k8slabfile or Vagrantfile.".into());
    }
    if !default_lab::is_name(lab) {
        return Err(format!(
            "`{lab}` is not a lab name. Labs: {}.",
            default_lab::builtin_names().join(", ")
        ));
    }
    let place = default_lab::place_here(&cwd, lab)?;
    let ask = |notice: &str, question: &str| ask_create(lab, notice, question);
    let (dir, t) = default_lab::for_init(place, default_lab::BASE, lab, &ask, &cwd)?;
    if let Some(e) = &t.fallback {
        println!(
            "Could not download the latest configuration, so using the built-in one.\n  ({e})\n"
        );
    }
    println!("Created the {lab} lab files in {}:", dir.display());
    for (name, _) in &t.files {
        println!("  {name}");
    }
    println!("\nTo start the lab, run:");
    if let Some(rel) = below(&dir, &cwd) {
        println!("  cd {rel}");
    }
    println!("  k8slab up");
    Ok(())
}

/// "1 node", "2 nodes"
fn count(n: usize, word: &str) -> String {
    match n {
        1 => format!("1 {word}"),
        _ => format!("{n} {word}s"),
    }
}

/// `cwd`와 다른 폴더이면 `cd`에 넘길 경로
fn below(dir: &Path, cwd: &Path) -> Option<String> {
    (dir != cwd).then(|| dir.strip_prefix(cwd).unwrap_or(dir).display().to_string())
}

/// 실습을 만들지 묻는다. 엉뚱한 폴더에서 실수로 실행해도 만들지 않도록 기본은 아니오다
fn ask_create(lab: &str, notice: &str, question: &str) -> Result<bool, String> {
    use std::io::IsTerminal;
    println!("{notice}\n");
    if !std::io::stdin().is_terminal() {
        return Err(format!(
            "Did not create the lab because input is not a terminal. Run `{}` in an empty folder, then run `k8slab up`.",
            init_command(lab)
        ));
    }
    yes(question)
}

/// 그 실습의 파일만 만드는 명령
fn init_command(lab: &str) -> String {
    match lab == default_lab::DEFAULT {
        true => "k8slab init".into(),
        false => format!("k8slab init {lab}"),
    }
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
        .map_err(|e| format!("failed to read input: {e}"))?;
    Ok(matches!(a.trim(), "y" | "Y" | "yes" | "YES"))
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    // 오래 걸리고 화면을 다시 그리는 명령 동안 Windows 기본 콘솔의 빠른 편집 모드를 비활성화하고 끝나면 되돌린다
    // (`progress::pause_quick_edit`). `snapshot restore`는 끝에 `up`을 한다
    let _quick_edit = match &cli.cmd {
        Cmd::Up { .. } | Cmd::Halt { .. } | Cmd::Snapshot(Snap::Restore { .. }) => {
            progress::pause_quick_edit()
        }
        _ => None,
    };
    match cli.cmd {
        Cmd::Up {
            names,
            no_provision,
            update,
        } => done(up_cmd(names, no_provision, update)),
        Cmd::Init { lab } => done(init(&lab)),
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
                    eprintln!("{}", sentence(&e));
                    ExitCode::FAILURE
                }
            }
        }
        Cmd::Convert { dir, force, check } => {
            if dir.is_file() {
                eprintln!("Specify a folder, not a file: {}", dir.display());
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
                        eprintln!("{}", sentence(&e));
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
        eprintln!("Note: {n}");
    }
}

fn convert(dir: &Path, force: bool) -> Result<(), String> {
    let out = dir.join("k8slabfile");
    if out.exists() && !force {
        return Err(format!(
            "{} already exists. Add `--force` to overwrite it.",
            out.display()
        ));
    }
    let path = dir.join("Vagrantfile");
    let (text, notes) =
        lab::convert(&read(&path)?).map_err(|e| format!("{}: {e}", path.display()))?;
    print_notes(&notes);
    let nodes = lab::parse(&text)?.nodes.len();
    std::fs::write(&out, text).map_err(|e| format!("failed to write {}: {e}", out.display()))?;
    println!("Created {} ({})", out.display(), count(nodes, "node"));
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
            eprintln!("{}", sentence(&e));
            ExitCode::from(2)
        }
        Ok((got, want, notes)) => match lab::first_diff("k8slabfile", &got, "Vagrantfile", &want) {
            Some(d) => {
                print_notes(&notes);
                println!("The k8slabfile and the Vagrantfile differ: {d}");
                ExitCode::from(1)
            }
            None => {
                println!(
                    "The k8slabfile and the Vagrantfile match ({}).",
                    count(got.nodes.len(), "node")
                );
                ExitCode::SUCCESS
            }
        },
    }
}

fn plan(file: &Path, arch: Option<String>) -> ExitCode {
    let src = match read(file) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{}", sentence(&e));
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
        graceful_halt: manage::GRACEFUL_HALT,
        new_uuid: Box::new(new_uuid),
        hypervisor,
        host_settings: Box::new(host_settings),
        ask_continue: Box::new(|msg| {
            use std::io::{IsTerminal, Write};
            println!("{msg}");
            println!();
            if !std::io::stdin().is_terminal() {
                println!("Input is not a terminal, so continuing without asking.\n");
                return true;
            }
            print!("Continue anyway? [Y/n] ");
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
                    "Input is not a terminal. Add `--force` (`-f`) to delete without asking."
                        .into(),
                );
            }
            print!("{q}");
            let _ = std::io::stdout().flush();
            let mut a = String::new();
            std::io::stdin()
                .read_line(&mut a)
                .map_err(|e| format!("failed to read input: {e}"))?;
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
                "Specify a node name (nodes in this lab: {}).",
                all.join(", ")
            ));
        }
    };
    let state = k8slab::state::State::load(dir)?;
    let info = up::existing_vm(env, &state, node)?
        .ok_or_else(|| format!("{}: VM not found. Run `k8slab up` first.", node.name))?;
    if info.state != vbox::VmState::Running {
        return Err(format!(
            "{}: VM is not running ({}). Run `k8slab up` first.",
            node.name,
            info.state.as_str()
        ));
    }
    let port = up::ssh_port_of(&info)
        .ok_or_else(|| format!("{}: No SSH port forwarding rule.", node.name))?;
    let key = sshcmd::key_path()?;
    let public = sshcmd::ensure_key(&key)?;
    sshcmd::install_key(&mut *(env.connect)(port)?, &public)?;
    sshcmd::run(port, &key, command)
}

fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("failed to read {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::{can_bind, init_command, node_names, Cli};
    use clap::{error::ErrorKind, CommandFactory, Parser};
    use k8slab::lab;
    use std::io::Read;
    use std::net::{TcpListener, TcpStream};

    #[test]
    fn errors_start_with_a_capital() {
        assert_eq!(
            super::sentence("failed to read x: y"),
            "Failed to read x: y"
        );
        assert_eq!(super::sentence("VM not found."), "VM not found.");
        // 노드 이름은 바꾸지 않는다
        assert_eq!(
            super::sentence("w2-k8s: VM not found."),
            "w2-k8s: VM not found."
        );
        assert_eq!(super::sentence(""), "");
    }

    #[test]
    fn lab_name_in_its_own_folder_means_every_node() {
        let cks = lab::parse(include_str!("../labs/cks/k8slabfile")).unwrap();
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(node_names(v(&["cks"]), &cks), v(&[]));
        assert_eq!(node_names(v(&["w1-k8s"]), &cks), v(&["w1-k8s"]));
        assert_eq!(node_names(v(&["ckad"]), &cks), v(&["ckad"]));
        assert_eq!(
            node_names(v(&["cks", "w1-k8s"]), &cks),
            v(&["cks", "w1-k8s"])
        );
        assert_eq!(node_names(v(&[]), &cks), v(&[]));
        assert_eq!(init_command("default"), "k8slab init");
        assert_eq!(init_command("cks"), "k8slab init cks");
    }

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
        // Windows는 0.0.0.0에서 듣는 프로그램이 처음 보는 것이면 방화벽 창을 띄운다. 시험은 빌드할 때마다 새 프로그램이다
        let any = if cfg!(windows) {
            "127.0.0.1:0"
        } else {
            "0.0.0.0:0"
        };
        let l = TcpListener::bind(any).unwrap();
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
        use socket2::{Domain, Socket, Type};
        let s = Socket::new(Domain::IPV4, Type::STREAM, None).unwrap();
        s.bind(&std::net::SocketAddr::from(([0, 0, 0, 0], 0)).into())
            .unwrap();
        // Windows에서는 방화벽 창이 뜨지 않게 묶기만 한다. SO_REUSEADDR을 켜지 않으므로 듣지 않는 포트도 다시 묶지 못한다
        #[cfg(not(windows))]
        s.listen(1).unwrap();
        let port = s.local_addr().unwrap().as_socket().unwrap().port();
        assert!(!can_bind(port));
    }
}
