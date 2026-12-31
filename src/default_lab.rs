//! 받아서 만드는 실습: 기본 실습(`default`)과 시험용 실습(`cks`, `ckad`, `cka`). 설정 파일이 없는 폴더에서 `up`(`up default`도 같다)이나
//! `up <실습 이름>`을 하면 템플릿을 받아 그 폴더에 적고 그것으로 `up`한다. `init`은 적기만 한다. 설계는 `docs/up.md`의
//! "기본 실습"과 "시험용 실습"에 있다.

use crate::boxes;
use crate::lab::{self, Lab, Provision};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// 템플릿을 받는 곳. 공개 저장소 main의 `labs/`를 가리키고 그 아래에 실습 이름의 폴더가 있다
pub const BASE: &str = "https://k8slab.kuberneteslab.dev/labs";

/// 이름 없이 `up`할 때의 실습
pub const DEFAULT: &str = "default";

/// 실습 이름으로 받는 글자: 영문 소문자, 숫자, `-`. 주소와 폴더 이름에 그대로 들어간다
pub fn is_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 32
        && !s.starts_with('-')
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// 그 실습의 템플릿 주소
pub fn url(base: &str, name: &str) -> String {
    format!("{base}/{name}")
}

/// 새 폴더를 만들 때의 이름
pub fn folder(name: &str) -> String {
    format!("k8slab-{name}")
}

/// k8slabfile의 VirtualBox 그룹이 `/k8slab-<이름>`이면 받아서 만든 실습의 폴더로 보고 그 이름을 돌려준다
pub fn name_of(lab: &Lab) -> Option<&str> {
    lab.group
        .as_deref()?
        .strip_prefix("/k8slab-")
        .filter(|n| is_name(n))
}

/// 안내에 적는 이름: "default lab", "cks lab"
fn label(name: &str) -> String {
    format!("{name} lab")
}

/// 최신 구성으로 바꿀지 물은 기록(`.k8slab/` 안). 같은 구성으로는 다시 묻지 않는다
const OFFERED: &str = "default-offer";

const CONFIG: &str = "k8slabfile";

/// 실습 1개의 파일들. 첫 번째가 k8slabfile이다
macro_rules! lab_files {
    ($lab:literal, $($file:literal),+ $(,)?) => {
        &[$(($file, include_str!(concat!("../labs/", $lab, "/", $file)))),+]
    };
}

/// 실행 파일에 넣어 둔 템플릿(릴리스할 때의 것). 받지 못하면 사용한다. 실습을 더하면 여기에도 더한다(시험이 확인한다)
const BUILTIN: &[(&str, &[(&str, &str)])] = &[
    (
        "default",
        lab_files!(
            "default",
            "k8slabfile",
            "k8s_env_build.sh",
            "k8s_pkg_cfg.sh",
            "controlplane_node.sh",
            "extra_k8s_pkgs.sh",
            "worker_nodes.sh",
        ),
    ),
    (
        "cks",
        lab_files!(
            "cks",
            "k8slabfile",
            "k8s_env_build.sh",
            "k8s_pkg_cfg.sh",
            "controlplane_node.sh",
            "node_tools.sh",
            "cluster_addons.sh",
            "cks_tools.sh",
            "docker.sh",
            "worker_nodes.sh",
        ),
    ),
    (
        "ckad",
        lab_files!(
            "ckad",
            "k8slabfile",
            "k8s_env_build.sh",
            "k8s_pkg_cfg.sh",
            "controlplane_node.sh",
            "extra_k8s_pkgs.sh",
            "ckad_tools.sh",
            "worker_nodes.sh",
        ),
    ),
    (
        "cka",
        lab_files!(
            "cka",
            "k8slabfile",
            "k8s_env_build.sh",
            "k8s_pkg_cfg.sh",
            "controlplane_node.sh",
            "extra_k8s_pkgs.sh",
            "cka_tools.sh",
            "worker_nodes.sh",
        ),
    ),
];

/// 실행 파일에 들어 있는 실습의 이름
pub fn builtin_names() -> Vec<&'static str> {
    BUILTIN.iter().map(|(n, _)| *n).collect()
}

/// 기본 실습의 파일과 그 내용
#[derive(Debug)]
pub struct Template {
    /// (파일 이름, 내용). 첫 번째가 k8slabfile이다
    pub files: Vec<(String, String)>,
    pub lab: Lab,
    /// 받지 못해 실행 파일에 넣어 둔 것을 사용하면 그 이유
    pub fallback: Option<String>,
}

/// 템플릿을 받는다. 받지 못하거나 이 버전의 k8slab이 읽지 못하면 넣어 둔 것을 사용한다. 넣어 둔 것도 없는 이름이면 오류다
/// (릴리스 뒤에 더한 실습은 받아야만 사용할 수 있다)
pub fn template(base: &str, name: &str) -> Result<Template, String> {
    match download(&url(base, name)) {
        Ok(t) => Ok(t),
        Err(e) => match builtin(name) {
            Some(t) => Ok(Template {
                fallback: Some(e),
                ..t
            }),
            None => Err(format!(
                "could not download a lab named `{name}` ({e}). Labs: {}.",
                builtin_names().join(", ")
            )),
        },
    }
}

fn builtin(name: &str) -> Option<Template> {
    let (_, files) = BUILTIN.iter().find(|(n, _)| *n == name)?;
    Some(Template {
        files: files
            .iter()
            .map(|(n, t)| (n.to_string(), t.to_string()))
            .collect(),
        lab: lab::parse(files[0].1).expect("the built-in template is checked by the tests"),
        fallback: None,
    })
}

/// 템플릿 주소에서 파일 1개를 받는 함수
type Get = Box<dyn Fn(&str) -> Result<String, String>>;

fn getter(url: &str) -> Result<Get, String> {
    // 받지 못하면 넣어 둔 것이 있으므로 오래 기다리지 않는다
    let agent = boxes::agent(url, Duration::from_secs(5), Duration::from_secs(10))?;
    let url = url.to_string();
    Ok(Box::new(move |name: &str| {
        let u = format!("{url}/{name}");
        agent
            .get(&u)
            .call()
            .and_then(|mut r| r.body_mut().read_to_string())
            .map_err(|e| format!("{u}: {}", boxes::chain(&e)))
    }))
}

/// k8slabfile을 받고 거기에 적힌 스크립트와 복사할 파일을 받는다
fn download(url: &str) -> Result<Template, String> {
    let get = getter(url)?;
    let config = get(CONFIG)?;
    complete(&get, config)
}

/// 받은 k8slabfile에 적힌 스크립트와 복사할 파일을 받는다
fn complete(get: &Get, config: String) -> Result<Template, String> {
    let lab = lab::parse(&config)?;
    let mut files = vec![(CONFIG.to_string(), config)];
    for name in sources(&lab)? {
        let text = get(&name)?;
        files.push((name, text));
    }
    Ok(Template {
        files,
        lab,
        fallback: None,
    })
}

/// 프로비저닝에 필요한 파일 이름. 실습 폴더 밖에 적지 않도록 같은 폴더의 파일 이름만 받는다
fn sources(lab: &Lab) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for p in lab.nodes.iter().flat_map(|n| &n.provision) {
        let name = match p {
            Provision::Script { path, .. } => path,
            Provision::Copy { source, .. } => source,
            Provision::Inline { .. } => continue,
        };
        let safe = !name.starts_with('.')
            && name != CONFIG
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
        if !safe {
            return Err(format!("file name not allowed in the template: {name:?}"));
        }
        if !out.contains(name) {
            out.push(name.clone());
        }
    }
    Ok(out)
}

/// 기본 실습을 둘 곳
#[derive(Debug, PartialEq)]
pub enum Place {
    /// 실행한 폴더
    Here,
    /// 그 아래의 새 폴더와 그렇게 하는 이유
    New(PathBuf, &'static str),
    /// 전에 만들어 둔 기본 실습
    Existing(PathBuf),
}

/// 실행한 폴더에 둘지 새 폴더(`folder`)를 만들지 정한다. 홈, 루트, 임시 폴더이거나 다른 파일이 있으면 새 폴더에 둔다.
/// `.git`처럼 점으로 시작하는 것은 빼고 본다
pub fn place(
    cwd: &Path,
    home: Option<&Path>,
    temps: &[PathBuf],
    folder: &str,
) -> Result<Place, String> {
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let here = real(cwd);
    let filled = std::fs::read_dir(cwd)
        .map_err(|e| format!("failed to read {}: {e}", cwd.display()))?
        .filter_map(Result::ok)
        .any(|e| !e.file_name().to_string_lossy().starts_with('.'));
    let why = if home.is_some_and(|h| real(h) == here) {
        "the home folder"
    } else if here.parent().is_none() {
        "the root folder"
    } else if temps.iter().any(|t| real(t) == here) {
        "a temporary folder"
    } else if filled {
        "a folder with other files"
    } else {
        return Ok(Place::Here);
    };
    let first = cwd.join(folder);
    if first.join(CONFIG).is_file() {
        return Ok(Place::Existing(first));
    }
    let free = std::iter::once(first)
        .chain((2..).map(|i| cwd.join(format!("{folder}-{i}"))))
        .find(|p| !p.exists())
        .expect("searches until a free name is found");
    Ok(Place::New(free, why))
}

/// 지금 폴더에서 그 실습을 둘 곳([`place`])
pub fn place_here(cwd: &Path, name: &str) -> Result<Place, String> {
    let mut temps = vec![std::env::temp_dir()];
    if cfg!(unix) {
        temps.extend(["/tmp", "/var/tmp"].map(PathBuf::from));
    }
    place(cwd, boxes::home().as_deref(), &temps, &folder(name))
}

/// 파일을 적는다. 이미 있는 파일은 덮어쓰지 않는다
pub fn write(dir: &Path, t: &Template) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("failed to create {}: {e}", dir.display()))?;
    for (name, text) in &t.files {
        let p = dir.join(name);
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&p)
            .and_then(|mut f| f.write_all(text.as_bytes()))
            .map_err(|e| format!("failed to write {}: {e}", p.display()))?;
    }
    Ok(())
}

/// 만들기 전에 보여 줄 내용: 버전(`[vars]`를 주석과 함께 그대로), 필요한 자원, 둘 곳
pub fn describe(t: &Template, place: &Place) -> String {
    let mut l = vec![format!(
        "==> {}",
        t.lab.title.0.as_deref().unwrap_or("Default lab")
    )];
    l.push(String::new());
    let vars = t.files[0]
        .1
        .lines()
        .skip_while(|l| l.trim() != "[vars]")
        .skip(1)
        .take_while(|l| !l.starts_with('['))
        .filter(|l| !l.trim().is_empty());
    l.extend(vars.map(|v| format!("    {v}")));
    l.push(String::new());
    let mb: u32 = t.lab.nodes.iter().filter_map(|n| n.memory).sum();
    let vms = match t.lab.nodes.len() {
        1 => "1 VM".to_string(),
        n => format!("{n} VMs"),
    };
    l.push(format!(
        "    The lab creates {vms} and uses {} GB of memory.",
        mb.div_ceil(1024)
    ));
    let ips: Vec<String> = t
        .lab
        .nodes
        .iter()
        .filter_map(|n| n.ip.map(|i| i.to_string()))
        .collect();
    l.push(format!("    IP: {}", ips.join(", ")));
    l.push(
        "    The lecture labs and other k8slab labs use the same IPs. Run one at a time.".into(),
    );
    if let Some(e) = &t.fallback {
        l.push(String::new());
        l.push(
            "    Could not download the latest configuration, so using the built-in one.".into(),
        );
        l.push(format!("    ({e})"));
    }
    l.push(String::new());
    match place {
        Place::New(d, why) => {
            l.push(format!(
                "    This is {why}, so the files go in a new folder:"
            ));
            l.push(format!("      {}", d.display()));
        }
        Place::Here => l.push("    The files go in this folder.".into()),
        Place::Existing(_) => {}
    }
    l.join("\n")
}

/// 안내를 보여 주고 질문의 답이 y인지 돌려준다. 입력이 터미널이 아니면 오류다
pub type Ask<'a> = &'a dyn Fn(&str, &str) -> Result<bool, String>;

/// 안내를 보여 주고 질문의 답이 y인지 돌려준다. 입력이 터미널이 아니면 안내만 보여 주고 None이다
pub type AskOnce<'a> = &'a dyn Fn(&str, &str) -> Result<Option<bool>, String>;

/// 이미 만든 기본 실습에서 VM을 새로 만들기 전에 부른다. 확인된 최신 구성(템플릿 주소의 k8slabfile)과 `[vars]`가 다르면
/// 최신 구성으로 바꿀지 묻는다. 같은 구성으로는 1번만 묻고 답은 `.k8slab/`에 남긴다. 스크립트만 다르면 묻지 않는다. 사용자가 직접
/// 수정했을 수 있기 때문이다. `update`이면 묻지 않고 바꾸며, `[vars]`가 같아도 다른 파일이 있으면 바꾼다. 다른 파일만 바꾸고
/// 이전 파일을 `.k8slab/backup-<시각>/`에 남긴다. 워커 수(`N`)는 그대로 둔다. 파일을 바꿨으면 true다
pub fn check_latest(dir: &Path, url: &str, update: bool, ask: AskOnce) -> Result<bool, String> {
    let path = dir.join(CONFIG);
    let src = std::fs::read_to_string(&path)
        .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    let here = versions(&src)?;
    // 받지 못하면 묻지 않고 지금 구성으로 만든다. 바꾸라고 했으면 알린다
    let fetched = getter(url).and_then(|get| {
        let config = get(CONFIG)?;
        let latest = versions(&config)?;
        Ok((get, config, latest))
    });
    let (get, config, latest) = match fetched {
        Ok(f) => f,
        Err(e) if update => {
            return Err(format!("Could not download the latest configuration: {e}"))
        }
        Err(_) => return Ok(false),
    };
    let diffs = differences(&here, &latest);
    if diffs.is_empty() && !update {
        return Ok(false);
    }
    let state = dir.join(".k8slab");
    let record = state.join(OFFERED);
    let sign = signature(&latest);
    let backup = format!("backup-{}", chrono::Local::now().format("%Y%m%d-%H%M%S"));
    if !update {
        if std::fs::read_to_string(&record).is_ok_and(|s| s == sign) {
            return Ok(false);
        }
        save(&state, &record, &sign)?;
        let answer = ask(
            &offer(&diffs, &backup, literal(&src, "N")?.is_some()),
            "Rebuild with the latest configuration?",
        )?;
        if answer != Some(true) {
            let now = match value(&here, "k8s_minor") {
                Some(v) => format!("Using this configuration (Kubernetes {v})."),
                None => "Using this configuration.".into(),
            };
            let again = if answer.is_some() {
                " You will not be asked again."
            } else {
                ""
            };
            println!("    {now}{again}");
            println!(
                "    To update later, run `k8slab destroy -f`, then run `k8slab up --update`.\n"
            );
            return Ok(false);
        }
    }
    let mut t = complete(&get, config)?;
    // 워커 수는 이 폴더의 값을 그대로 둔다
    if let Some(n) = literal(&src, "N")? {
        t.files[0].1 = set_var(&t.files[0].1, "N", &n);
        lab::parse(&t.files[0].1)?;
    }
    let changed = changed_files(dir, &t.files);
    if changed.is_empty() {
        println!("The lab already uses the latest verified configuration.\n");
        return Ok(false);
    }
    let keep = state.join(&backup);
    std::fs::create_dir_all(&keep)
        .map_err(|e| format!("failed to create {}: {e}", keep.display()))?;
    for (name, _) in &changed {
        let old = dir.join(name);
        if old.is_file() {
            std::fs::copy(&old, keep.join(name))
                .map_err(|e| format!("failed to back up {}: {e}", old.display()))?;
        }
    }
    for (name, text) in &changed {
        let p = dir.join(name);
        std::fs::write(&p, text).map_err(|e| format!("failed to write {}: {e}", p.display()))?;
    }
    save(&state, &record, &sign)?;
    let names: Vec<&str> = changed.iter().map(|(name, _)| name.as_str()).collect();
    println!("{}\n", updated(&names, &backup));
    Ok(true)
}

/// 이 폴더의 것과 다르거나 이 폴더에 없는 템플릿 파일. k8slabfile은 글자가 아니라 값을 비교한다. 사용자가 주석을 달거나 칸을 맞춘
/// 것만으로 바꾸지 않기 위해서다. 줄바꿈이 CRLF인 것도 같은 파일로 본다. Windows에서는 저장하기만 해도 CRLF가 될 수 있고, 여러 줄
/// 문자열(`note`)에는 `\r`이 남아 값까지 다르게 나온다. 스크립트의 CRLF는 VM에 올릴 때 LF로 바꾼다
fn changed_files<'a>(dir: &Path, files: &'a [(String, String)]) -> Vec<&'a (String, String)> {
    let values = |s: &str| s.parse::<toml::Table>().ok();
    let read =
        |name: &str| std::fs::read_to_string(dir.join(name)).map(|s| s.replace("\r\n", "\n"));
    files
        .iter()
        .filter(|(name, text)| match read(name) {
            Ok(here) if name == CONFIG => values(&here) != values(text),
            Ok(here) => here != *text,
            Err(_) => true,
        })
        .collect()
}

/// 바꾼 뒤에 보여 줄 안내. 직접 수정한 파일이 바뀌었는지 알 수 있게 바뀐 파일의 이름을 적는다
fn updated(names: &[&str], backup: &str) -> String {
    let mut l = vec![
        "==> Updated to the latest configuration".to_string(),
        String::new(),
        "    Changed files:".into(),
    ];
    l.extend(names.iter().map(|n| format!("      {n}")));
    l.push(String::new());
    l.push(format!("    The previous files are in .k8slab/{backup}/."));
    l.join("\n")
}

fn save(state: &Path, record: &Path, sign: &str) -> Result<(), String> {
    std::fs::create_dir_all(state)
        .and_then(|_| std::fs::write(record, sign))
        .map_err(|e| format!("failed to write {}: {e}", record.display()))
}

/// `[vars]`에서 워커 수(`N`)를 뺀 값. 파일에 적힌 순서다
fn versions(src: &str) -> Result<Vec<(String, String)>, String> {
    let t: toml::Table = src
        .parse()
        .map_err(|e| format!("failed to read the k8slabfile: {e}"))?;
    let Some(toml::Value::Table(vars)) = t.get("vars") else {
        return Ok(Vec::new());
    };
    Ok(var_names(src)
        .into_iter()
        .filter(|n| n != "N")
        .filter_map(|n| {
            // `[vars]`의 값은 정수와 문자열뿐이다
            let v = match vars.get(&n)? {
                toml::Value::String(s) => s.clone(),
                toml::Value::Integer(i) => i.to_string(),
                _ => return None,
            };
            Some((n, v))
        })
        .collect())
}

/// `[vars]` 절에 적힌 이름(파일 순서)
fn var_names(src: &str) -> Vec<String> {
    let mut inside = false;
    let mut out = Vec::new();
    for l in src.lines() {
        let t = l.trim();
        if t.starts_with('[') {
            inside = t == "[vars]";
        } else if inside {
            if let Some((name, _)) = t.split_once('=') {
                let name = name.trim();
                if !name.is_empty() && !name.starts_with('#') {
                    out.push(name.to_string());
                }
            }
        }
    }
    out
}

fn value<'a>(vars: &'a [(String, String)], name: &str) -> Option<&'a str> {
    vars.iter()
        .find(|(n, _)| n == name)
        .map(|(_, v)| v.as_str())
}

/// 값이 다른 이름과 (이 실습, 최신). 한쪽에만 있으면 "없음"
fn differences(here: &[(String, String)], latest: &[(String, String)]) -> Vec<[String; 3]> {
    let mut names: Vec<&str> = latest.iter().map(|(n, _)| n.as_str()).collect();
    names.extend(
        here.iter()
            .map(|(n, _)| n.as_str())
            .filter(|n| value(latest, n).is_none()),
    );
    names
        .into_iter()
        .filter_map(|n| {
            let (a, b) = (value(here, n), value(latest, n));
            (a != b).then(|| [n, a.unwrap_or("none"), b.unwrap_or("none")].map(str::to_string))
        })
        .collect()
}

/// 같은 구성인지 알아볼 기록
fn signature(vars: &[(String, String)]) -> String {
    vars.iter().map(|(n, v)| format!("{n}={v}\n")).collect()
}

/// 바꿀지 묻기 전에 보여 줄 안내. 워커 수(`N`)가 있는 실습이면 그것을 그대로 둔다고 알린다
fn offer(diffs: &[[String; 3]], backup: &str, keeps_n: bool) -> String {
    let head = ["Name", "This lab", "Latest"].map(str::to_string);
    let rows: Vec<&[String; 3]> = std::iter::once(&head).chain(diffs).collect();
    let w = |i: usize| {
        rows.iter()
            .map(|r| crate::progress::display_width(&r[i]))
            .max()
            .unwrap_or(0)
    };
    let (a, b) = (w(0), w(1));
    let mut l = vec![
        "==> A newer verified configuration is available".to_string(),
        String::new(),
    ];
    for r in rows {
        l.push(format!(
            "    {}   {}   {}",
            crate::progress::pad(&r[0], a),
            crate::progress::pad(&r[1], b),
            r[2]
        ));
    }
    l.push(String::new());
    l.push(
        match keeps_n {
            true => {
                "    Rebuilding updates the files in this folder and keeps the worker count (N)."
            }
            false => "    Rebuilding updates the files in this folder.",
        }
        .into(),
    );
    l.push(format!(
        "    The current files are kept in .k8slab/{backup}/."
    ));
    l.join("\n")
}

/// `[vars]`의 값을 파일에 적힌 모양(TOML 값) 그대로
fn literal(src: &str, name: &str) -> Result<Option<String>, String> {
    let t: toml::Table = src
        .parse()
        .map_err(|e| format!("failed to read the k8slabfile: {e}"))?;
    Ok(match t.get("vars").and_then(|v| v.get(name)) {
        Some(toml::Value::Integer(i)) => Some(i.to_string()),
        Some(toml::Value::String(s)) => Some(format!(
            "\"{}\"",
            s.replace('\\', "\\\\").replace('"', "\\\"")
        )),
        _ => None,
    })
}

/// `[vars]`의 값 1개를 바꾼다. 주석은 같은 자리에 둔다
fn set_var(src: &str, name: &str, literal: &str) -> String {
    let mut inside = false;
    let mut out: Vec<String> = Vec::new();
    for l in src.lines() {
        let t = l.trim();
        if t.starts_with('[') {
            inside = t == "[vars]";
        }
        let found = inside
            .then(|| t.split_once('='))
            .flatten()
            .filter(|(n, _)| n.trim() == name);
        let Some((_, rest)) = found else {
            out.push(l.to_string());
            continue;
        };
        let indent = &l[..l.len() - l.trim_start().len()];
        let rest = rest.trim_start();
        // 값이 따옴표로 시작하지 않을 때만 #을 주석으로 본다(워커 수는 정수다)
        let (old, comment) = match rest.find('#').filter(|_| !rest.starts_with('"')) {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, ""),
        };
        let line = if comment.is_empty() {
            format!("{indent}{name} = {literal}")
        } else {
            let gap = old.len().saturating_sub(literal.len()).max(1);
            format!("{indent}{name} = {literal}{}{comment}", " ".repeat(gap))
        };
        out.push(line);
    }
    let mut s = out.join("\n");
    if src.ends_with('\n') {
        s.push('\n');
    }
    s
}

/// `up`할 실습을 준비하고 그 폴더를 돌려준다
pub fn for_up(
    place: Place,
    base: &str,
    name: &str,
    ask: Ask,
    cwd: &Path,
) -> Result<PathBuf, String> {
    if let Place::Existing(d) = place {
        let notice = format!(
            "==> Found a {} created earlier\n\n      {}",
            label(name),
            d.display()
        );
        return if ask(&notice, "Start this lab?")? {
            Ok(d)
        } else {
            Err("Did not start the lab.".into())
        };
    }
    let t = template(base, name)?;
    if !ask(&describe(&t, &place), "Create and start the lab?")? {
        return Err("Did not create the lab.".into());
    }
    let dir = match place {
        Place::New(d, _) => d,
        _ => cwd.to_path_buf(),
    };
    write(&dir, &t)?;
    Ok(dir)
}

/// 실습의 파일만 만들고 그 폴더를 돌려준다. 빈 폴더이면 묻지 않는다
pub fn for_init(
    place: Place,
    base: &str,
    name: &str,
    ask: Ask,
    cwd: &Path,
) -> Result<(PathBuf, Template), String> {
    let t = template(base, name)?;
    let dir = match &place {
        Place::Existing(d) => {
            return Err(format!(
                "A {} already exists in {}. To create another one, run `k8slab init {name}` in a different folder.",
                label(name),
                d.display()
            ))
        }
        Place::Here => cwd.to_path_buf(),
        Place::New(d, _) => {
            if !ask(&describe(&t, &place), "Create the lab?")? {
                return Err("Did not create the lab.".into());
            }
            d.clone()
        }
    };
    write(&dir, &t)?;
    Ok((dir, t))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boxes::testserver::{serve, Route};
    use std::cell::RefCell;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("k8slab-default-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// 시험에서 받는 실습의 이름(넣어 둔 템플릿이 없는 이름)과 그 폴더
    const DEMO: &str = "demo";
    const FOLDER: &str = "k8slab-demo";

    /// 같은 파일을 주소 바로 아래(`check_latest`가 받는 실습 주소)와 `demo`, `default` 실습 이름 아래에서 내준다
    fn server(files: &[(&str, &str)]) -> String {
        let routes: Vec<Route> = ["", "/demo", "/default"]
            .iter()
            .flat_map(|prefix| {
                files.iter().map(move |(n, t)| Route {
                    path: format!("{prefix}/{n}"),
                    body: t.as_bytes().to_vec(),
                    ..Route::default()
                })
            })
            .collect();
        serve(move |_| routes)
    }

    const SMALL: &str = r#"
[vars]
v = "9.9"  # 시험 버전

[lab]
box = "sysnet4admin/Ubuntu-k8s"
title = "시험 {v}"

[[node]]
name = "cp"
memory = 4096
ip = "192.168.1.10"
provision = [{ script = "a.sh" }, { copy = "b.yaml", to = "/tmp/b.yaml" }, { script = "a.sh" }]
"#;

    /// 실행 파일에 넣는 파일이 k8slabfile에 적힌 것과 같다. 스크립트를 더하면 [`BUILTIN`]에도 더해야 한다
    #[test]
    fn builtin_has_every_file() {
        assert_eq!(builtin_names(), ["default", "cks", "ckad", "cka"]);
        for (name, nodes) in [("default", 4), ("cks", 3), ("ckad", 3), ("cka", 3)] {
            let t = builtin(name).unwrap();
            let mut want = vec![CONFIG.to_string()];
            want.extend(sources(&t.lab).unwrap());
            let mut have: Vec<_> = t.files.iter().map(|f| f.0.clone()).collect();
            assert_eq!(have[0], CONFIG, "{name}: 첫 번째가 k8slabfile이다");
            want.sort();
            have.sort();
            assert_eq!(have, want, "{name}");
            assert_eq!(t.lab.nodes.len(), nodes, "{name}");
            // 그룹으로 실습 폴더를 알아본다. VM 이름은 강의 실습, 다른 실습과 겹치지 않는다
            assert_eq!(name_of(&t.lab), Some(name));
            let suffix = format!("(k8slab-{name})");
            assert!(
                t.lab
                    .nodes
                    .iter()
                    .all(|n| n.vm_name.as_ref().unwrap().ends_with(&suffix)),
                "{name}"
            );
        }
        assert!(builtin("nolab").is_none());
    }

    /// ckad와 cka는 기본 실습에 스크립트를 더한 것이다. 같은 이름의 스크립트는 기본 실습의 것과 같게 둔다. cka의
    /// `k8s_pkg_cfg.sh`만 한 패치 낮게 설치하는 인자를 더해 다르다
    #[test]
    fn ckad_and_cka_share_the_default_scripts() {
        let default = builtin("default").unwrap();
        for (lab, differs) in [("ckad", None), ("cka", Some("k8s_pkg_cfg.sh"))] {
            let t = builtin(lab).unwrap();
            for (name, text) in &default.files[1..] {
                let found = t.files.iter().find(|f| &f.0 == name).map(|f| &f.1);
                if differs == Some(name.as_str()) {
                    assert!(
                        found.is_some_and(|f| f != text && f.contains("= prev")),
                        "{lab}: {name}"
                    );
                } else {
                    assert_eq!(found, Some(text), "{lab}: {name}");
                }
            }
        }
    }

    #[test]
    fn lab_names() {
        for ok in ["default", "cks", "ckad", "cka", "k8s-1"] {
            assert!(is_name(ok), "{ok}");
        }
        for bad in ["", "CKS", "cp-k8s-1.35.0", "-x", "a/b", "../x", "a b"] {
            assert!(!is_name(bad), "{bad}");
        }
        assert_eq!(
            url(BASE, "cks"),
            "https://k8slab.kuberneteslab.dev/labs/cks"
        );
        assert_eq!(folder("cks"), "k8slab-cks");
        let mut lab = builtin("cks").unwrap().lab;
        assert_eq!(name_of(&lab), Some("cks"));
        lab.group = Some("/k8s-U1.35.0-ctrd-2.2(github_SysNet4Admin)".into());
        assert_eq!(name_of(&lab), None);
        lab.group = None;
        assert_eq!(name_of(&lab), None);
    }

    #[test]
    fn downloads_the_files_the_config_names() {
        let url = server(&[(CONFIG, SMALL), ("a.sh", "echo a"), ("b.yaml", "b: 1")]);
        let t = template(&url, DEMO).unwrap();
        assert_eq!(t.fallback, None);
        let names: Vec<_> = t.files.iter().map(|f| f.0.as_str()).collect();
        assert_eq!(names, [CONFIG, "a.sh", "b.yaml"]);
        assert_eq!(t.files[1].1, "echo a");
    }

    #[test]
    fn falls_back_to_the_builtin() {
        // 파일이 없거나, 이 버전이 모르는 키가 있거나, 폴더 밖의 경로가 있으면 넣어 둔 것을 사용한다
        let newer = SMALL.replace("title =", "future = 1\ntitle =");
        let outside = SMALL.replace("\"b.yaml\"", "\"../b.yaml\"");
        for (cfg, why) in [(SMALL, "a.sh"), (&newer, "future"), (&outside, "../b.yaml")] {
            let base = server(&[(CONFIG, cfg)]);
            let t = template(&base, DEFAULT).unwrap();
            let e = t.fallback.unwrap();
            assert!(e.contains(why), "{e}");
            assert_eq!(t.lab.nodes.len(), 4);
            // 넣어 둔 것이 없는 이름이면 오류다
            let e = template(&base, DEMO).unwrap_err();
            assert!(
                e.starts_with("could not download a lab named `demo` (") && e.contains(why),
                "{e}"
            );
            assert!(e.ends_with("Labs: default, cks, ckad, cka."), "{e}");
        }
    }

    /// 템플릿 주소에 둘 것: SMALL에 워커 수를 더한 것
    fn small(v: &str, n: u32) -> String {
        SMALL
            .replace("v = \"9.9\"", &format!("v = \"{v}\""))
            .replace(
                "[vars]\n",
                &format!("[vars]\nN = {n}            # 워커 수\n"),
            )
    }

    #[test]
    fn offers_the_latest_once() {
        let d = tmp("offer");
        // 이 폴더: 버전이 낮고 워커 수를 바꿨다
        std::fs::write(d.join(CONFIG), small("9.8", 5)).unwrap();
        std::fs::write(d.join("a.sh"), "echo old").unwrap();
        let url = server(&[
            (CONFIG, &small("9.9", 3)),
            ("a.sh", "echo new"),
            ("b.yaml", "b: 1"),
        ]);
        let asked = RefCell::new(Vec::new());
        let no = |n: &str, q: &str| {
            asked.borrow_mut().push(format!("{n}\n{q}"));
            Ok(Some(false))
        };
        assert_eq!(check_latest(&d, &url, false, &no), Ok(false));
        assert_eq!(check_latest(&d, &url, false, &no), Ok(false));
        let asked = asked.into_inner();
        assert_eq!(asked.len(), 1, "같은 구성으로는 1번만 묻는다");
        for s in [
            "==> A newer verified configuration is available",
            "    Name   This lab   Latest",
            "    v      9.8        9.9",
            "Rebuild with the latest configuration?",
        ] {
            assert!(asked[0].contains(s), "{s}\n{}", asked[0]);
        }
        assert!(!asked[0].contains("    N "), "워커 수는 비교하지 않는다");
        assert_eq!(std::fs::read_to_string(d.join("a.sh")).unwrap(), "echo old");

        // --update: 묻지 않고 바꾸고 워커 수는 그대로 둔다. 지금 파일은 백업한다
        let never =
            |_: &str, _: &str| -> Result<Option<bool>, String> { panic!("묻지 않는다") };
        assert_eq!(check_latest(&d, &url, true, &never), Ok(true));
        let now = std::fs::read_to_string(d.join(CONFIG)).unwrap();
        assert!(now.contains("v = \"9.9\""), "{now}");
        assert!(now.contains("N = 5            # 워커 수"), "{now}");
        assert_eq!(std::fs::read_to_string(d.join("a.sh")).unwrap(), "echo new");
        assert_eq!(std::fs::read_to_string(d.join("b.yaml")).unwrap(), "b: 1");
        let backups: Vec<_> = std::fs::read_dir(d.join(".k8slab"))
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_dir())
            .collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(
            std::fs::read_to_string(backups[0].join("a.sh")).unwrap(),
            "echo old"
        );
        assert!(std::fs::read_to_string(backups[0].join(CONFIG))
            .unwrap()
            .contains("9.8"));
        assert!(
            !backups[0].join("b.yaml").exists(),
            "없던 파일은 백업하지 않는다"
        );
        // 같으면 바꾸지 않는다
        assert_eq!(check_latest(&d, &url, true, &never), Ok(false));
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// 버전이 같은 실습 폴더와 그 템플릿 주소. 이 폴더는 워커 수를 바꿨고 `a.sh`가 예전 것이다
    fn same_versions(name: &str) -> (PathBuf, String) {
        let d = tmp(name);
        std::fs::write(d.join(CONFIG), small("9.9", 5)).unwrap();
        std::fs::write(d.join("a.sh"), "echo old").unwrap();
        std::fs::write(d.join("b.yaml"), "b: 1").unwrap();
        let url = server(&[
            (CONFIG, &small("9.9", 3)),
            ("a.sh", "echo new"),
            ("b.yaml", "b: 1"),
        ]);
        (d, url)
    }

    fn never(_: &str, _: &str) -> Result<Option<bool>, String> {
        panic!("묻지 않는다")
    }

    #[test]
    fn update_brings_changed_scripts_when_the_versions_match() {
        let (d, url) = same_versions("scripts");
        let read = |n: &str| std::fs::read_to_string(d.join(n)).unwrap();
        // 옵션 없이 up하면 스크립트만 다를 때 묻지도 바꾸지도 않는다
        assert_eq!(check_latest(&d, &url, false, &never), Ok(false));
        assert_eq!(read("a.sh"), "echo old");
        assert!(!d.join(".k8slab").exists());
        // --update이면 다른 파일만 바꾸고 그 파일의 이전 내용을 남긴다. 워커 수는 그대로다
        assert_eq!(check_latest(&d, &url, true, &never), Ok(true));
        assert_eq!(read("a.sh"), "echo new");
        assert_eq!(read(CONFIG), small("9.9", 5));
        let backup = std::fs::read_dir(d.join(".k8slab"))
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .find(|p| p.is_dir())
            .unwrap();
        let kept: Vec<_> = std::fs::read_dir(&backup)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(kept, ["a.sh"]);
        assert_eq!(
            std::fs::read_to_string(backup.join("a.sh")).unwrap(),
            "echo old"
        );
        // 이제 같으므로 다시 바꾸지 않는다
        assert_eq!(check_latest(&d, &url, true, &never), Ok(false));
        // 이 폴더에 없는 파일은 다시 받는다
        std::fs::remove_file(d.join("b.yaml")).unwrap();
        assert_eq!(check_latest(&d, &url, true, &never), Ok(true));
        assert_eq!(read("b.yaml"), "b: 1");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn update_keeps_a_k8slabfile_whose_values_are_the_same() {
        let (d, url) = same_versions("values");
        let read = || std::fs::read_to_string(d.join(CONFIG)).unwrap();
        // 주석을 달고 칸을 다르게 맞췄다
        let mine = format!(
            "# 내 메모\n{}",
            small("9.9", 10).replace("v = ", "v   =   ")
        );
        std::fs::write(d.join(CONFIG), &mine).unwrap();
        // 스크립트만 바꾼다
        assert_eq!(check_latest(&d, &url, true, &never), Ok(true));
        assert_eq!(read(), mine);
        assert_eq!(check_latest(&d, &url, true, &never), Ok(false));
        // 값이 다르면 템플릿의 것으로 바꾼다. 워커 수는 그대로다
        std::fs::write(d.join(CONFIG), mine.replace("4096", "8192")).unwrap();
        assert_eq!(check_latest(&d, &url, true, &never), Ok(true));
        assert_eq!(read(), set_var(&small("9.9", 3), "N", "10"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn update_ignores_crlf_line_endings() {
        // 값과 내용은 같고 줄바꿈만 CRLF인 파일(Windows의 편집기나 PowerShell로 저장한 것)은 바꾸지 않는다. 여러 줄 문자열에는
        // `\r`이 남아 값까지 달라 보인다
        let d = tmp("crlf");
        let config = small("9.9", 3).replace(
            "name = \"cp\"\n",
            "name = \"cp\"\nnote = \"\"\"\nfirst line\nsecond line\n\"\"\"\n",
        );
        assert!(config.contains("second line"), "{config}");
        let url = server(&[
            (CONFIG, &config),
            ("a.sh", "echo new\n"),
            ("b.yaml", "b: 1"),
        ]);
        std::fs::write(d.join("b.yaml"), "b: 1").unwrap();
        let mine = format!("# 내 메모\n{config}").replace('\n', "\r\n");
        std::fs::write(d.join(CONFIG), &mine).unwrap();
        std::fs::write(d.join("a.sh"), "echo new\r\n").unwrap();
        let read = |n: &str| std::fs::read_to_string(d.join(n)).unwrap();
        assert_eq!(check_latest(&d, &url, true, &never), Ok(false));
        assert_eq!(
            (read(CONFIG), read("a.sh")),
            (mine.clone(), "echo new\r\n".into())
        );
        // 내용까지 다르면 전처럼 그 파일만 바꾼다
        std::fs::write(d.join("a.sh"), "echo mine\r\n").unwrap();
        assert_eq!(check_latest(&d, &url, true, &never), Ok(true));
        assert_eq!((read(CONFIG), read("a.sh")), (mine, "echo new\n".into()));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn update_notice_names_the_files() {
        assert_eq!(
            updated(&["a.sh", "b.sh"], "backup-20261228-103430"),
            "==> Updated to the latest configuration\n\n    Changed files:\n      a.sh\n      b.sh\n\n    \
             The previous files are in .k8slab/backup-20261228-103430/."
        );
        for name in builtin_names() {
            let t = builtin(name).unwrap();
            let all: Vec<&str> = t.files.iter().map(|f| f.0.as_str()).collect();
            for l in updated(&all, "backup-20261228-103430").lines() {
                assert!(crate::progress::display_width(l) <= 80, "{name}: {l}");
            }
        }
    }

    #[test]
    fn asks_again_for_a_newer_one_and_stays_quiet_offline() {
        let d = tmp("offer2");
        std::fs::write(d.join(CONFIG), small("9.8", 3)).unwrap();
        let files = |v: &str| {
            [
                (CONFIG, small(v, 3)),
                ("a.sh", "echo a".into()),
                ("b.yaml", "b".into()),
            ]
        };
        let serve_v = |v: &str| {
            let f = files(v);
            server(&f.iter().map(|(n, t)| (*n, t.as_str())).collect::<Vec<_>>())
        };
        let count = RefCell::new(0);
        let no = |_: &str, _: &str| {
            *count.borrow_mut() += 1;
            Ok(Some(false))
        };
        assert_eq!(check_latest(&d, &serve_v("9.9"), false, &no), Ok(false));
        // 구성이 다시 올라가면 1번 더 묻는다
        assert_eq!(check_latest(&d, &serve_v("10.0"), false, &no), Ok(false));
        assert_eq!(check_latest(&d, &serve_v("10.0"), false, &no), Ok(false));
        assert_eq!(*count.borrow(), 2);
        // 입력이 터미널이 아니면 안내만 하고 그대로 만든다(그 뒤로는 알리지 않는다)
        let tty_less = |_: &str, _: &str| -> Result<Option<bool>, String> {
            *count.borrow_mut() += 1;
            Ok(None)
        };
        assert_eq!(
            check_latest(&d, &serve_v("10.1"), false, &tty_less),
            Ok(false)
        );
        assert_eq!(
            check_latest(&d, &serve_v("10.1"), false, &tty_less),
            Ok(false)
        );
        assert_eq!(*count.borrow(), 3);
        // y이면 바꾼다
        let yes = |_: &str, _: &str| Ok(Some(true));
        assert_eq!(check_latest(&d, &serve_v("10.2"), false, &yes), Ok(true));
        assert!(std::fs::read_to_string(d.join(CONFIG))
            .unwrap()
            .contains("10.2"));
        // 받지 못하면 묻지 않고 그대로 만든다. --update이면 알린다
        let offline = server(&[]);
        let never =
            |_: &str, _: &str| -> Result<Option<bool>, String> { panic!("묻지 않는다") };
        std::fs::write(d.join(CONFIG), small("9.8", 3)).unwrap();
        assert_eq!(check_latest(&d, &offline, false, &never), Ok(false));
        let e = check_latest(&d, &offline, true, &never).unwrap_err();
        assert!(
            e.starts_with("Could not download the latest configuration"),
            "{e}"
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn sets_a_var_and_keeps_the_comment() {
        let src = "[vars]\nN = 3                  # 워커 수\nk = \"N\"\n\n[lab]\nN = 1\n";
        assert_eq!(
            set_var(src, "N", "10"),
            "[vars]\nN = 10                 # 워커 수\nk = \"N\"\n\n[lab]\nN = 1\n"
        );
        assert_eq!(set_var("[vars]\nN=3", "N", "4"), "[vars]\nN = 4");
        assert_eq!(var_names(src), ["N", "k"]);
    }

    #[test]
    fn chooses_where_to_put_it() {
        let d = tmp("place");
        let lab = d.join("lab");
        std::fs::create_dir_all(lab.join(".git")).unwrap();
        assert_eq!(place(&lab, None, &[], FOLDER), Ok(Place::Here));
        let new = |p: &Path, why| Ok(Place::New(p.join(FOLDER), why));
        assert_eq!(
            place(&lab, Some(&lab), &[], FOLDER),
            new(&lab, "the home folder")
        );
        assert_eq!(
            place(&lab, None, std::slice::from_ref(&lab), FOLDER),
            new(&lab, "a temporary folder")
        );
        std::fs::write(lab.join("memo.txt"), "").unwrap();
        assert_eq!(
            place(&lab, None, &[], FOLDER),
            new(&lab, "a folder with other files")
        );
        // 이름이 있으면 다음 번호, 그 안에 기본 실습이 있으면 그것을 알린다
        std::fs::create_dir(lab.join(FOLDER)).unwrap();
        assert_eq!(
            place(&lab, None, &[], FOLDER),
            Ok(Place::New(
                lab.join("k8slab-demo-2"),
                "a folder with other files"
            ))
        );
        std::fs::write(lab.join(FOLDER).join(CONFIG), "").unwrap();
        assert_eq!(
            place(&lab, None, &[], FOLDER),
            Ok(Place::Existing(lab.join(FOLDER)))
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn asks_before_creating() {
        let d = tmp("ask");
        let url = server(&[(CONFIG, SMALL), ("a.sh", "echo a"), ("b.yaml", "b: 1")]);
        let shown = RefCell::new(String::new());
        let no = |n: &str, _: &str| {
            *shown.borrow_mut() = n.to_string();
            Ok(false)
        };
        let new = d.join(FOLDER);
        assert!(for_up(
            Place::New(new.clone(), "the home folder"),
            &url,
            DEMO,
            &no,
            &d
        )
        .is_err());
        assert!(!new.exists());
        for s in [
            "==> 시험 9.9",
            "v = \"9.9\"  # 시험 버전",
            "The lab creates 1 VM and uses 4 GB of memory",
            "192.168.1.10",
            "This is the home folder, so the files go in a new folder",
        ] {
            assert!(shown.borrow().contains(s), "{s}: {}", shown.borrow());
        }
        let yes = |_: &str, _: &str| Ok(true);
        let got = for_up(
            Place::New(new.clone(), "the home folder"),
            &url,
            DEMO,
            &yes,
            &d,
        )
        .unwrap();
        assert_eq!(got, new);
        assert_eq!(std::fs::read_to_string(new.join("a.sh")).unwrap(), "echo a");
        // 전에 만든 것은 덮어쓰지 않고 그대로 시작한다
        let asked = RefCell::new(String::new());
        let start = |n: &str, _: &str| {
            *asked.borrow_mut() = n.to_string();
            Ok(true)
        };
        assert_eq!(
            for_up(Place::Existing(new.clone()), &url, DEMO, &start, &d).unwrap(),
            new
        );
        assert!(
            asked
                .borrow()
                .starts_with("==> Found a demo lab created earlier"),
            "{}",
            asked.borrow()
        );
        let e = for_init(Place::Existing(new), &url, DEMO, &yes, &d).unwrap_err();
        assert!(e.starts_with("A demo lab already exists in "), "{e}");
        assert!(
            e.contains("run `k8slab init demo` in a different folder"),
            "{e}"
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn init_in_an_empty_folder_does_not_ask() {
        let d = tmp("init");
        let url = server(&[(CONFIG, SMALL), ("a.sh", "echo a"), ("b.yaml", "b: 1")]);
        let never = |_: &str, _: &str| -> Result<bool, String> { panic!("묻지 않습니다") };
        let (dir, t) = for_init(Place::Here, &url, DEMO, &never, &d).unwrap();
        assert_eq!((dir.as_path(), t.files.len()), (d.as_path(), 3));
        assert!(d.join(CONFIG).is_file());
        // 있는 파일은 덮어쓰지 않는다
        assert!(for_init(Place::Here, &url, DEMO, &never, &d).is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn notice_fits_in_80_columns() {
        for name in builtin_names() {
            let t = builtin(name).unwrap();
            let d = describe(&t, &Place::Here);
            for l in d.lines() {
                assert!(crate::progress::display_width(l) <= 80, "{name}: {l}");
            }
        }
    }

    #[test]
    fn offer_mentions_the_worker_count_only_when_the_lab_has_one() {
        let diffs = [["v".to_string(), "1".to_string(), "2".to_string()]];
        assert!(offer(&diffs, "b", true).contains("and keeps the worker count (N)."));
        let no_n = offer(&diffs, "b", false);
        assert!(
            no_n.contains("Rebuilding updates the files in this folder.\n"),
            "{no_n}"
        );
        assert!(!no_n.contains("worker count"), "{no_n}");
    }
}
