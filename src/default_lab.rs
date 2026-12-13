//! 기본 실습. 설정 파일이 없는 폴더에서 `up`(`up default`도 같다)하면 템플릿을 받아 그 폴더에 적고 그것으로 `up`한다.
//! `init`은 적기만 한다. 설계는 `docs/up.md`의 "기본 실습"에 있다.

use crate::boxes;
use crate::lab::{self, Lab, Provision};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// 템플릿을 받는 곳. 공개 저장소 main의 `labs/default/`를 가리킨다
pub const URL: &str = "https://k8slab.kuberneteslab.dev/labs/default";

/// 새 폴더를 만들 때의 이름
pub const FOLDER: &str = "k8slab-default";

const CONFIG: &str = "k8slabfile";

/// 실행 파일에 넣어 둔 템플릿(릴리스할 때의 것). 받지 못하면 사용한다
const BUILTIN: [(&str, &str); 6] = [
    (CONFIG, include_str!("../labs/default/k8slabfile")),
    (
        "k8s_env_build.sh",
        include_str!("../labs/default/k8s_env_build.sh"),
    ),
    (
        "k8s_pkg_cfg.sh",
        include_str!("../labs/default/k8s_pkg_cfg.sh"),
    ),
    (
        "controlplane_node.sh",
        include_str!("../labs/default/controlplane_node.sh"),
    ),
    (
        "extra_k8s_pkgs.sh",
        include_str!("../labs/default/extra_k8s_pkgs.sh"),
    ),
    (
        "worker_nodes.sh",
        include_str!("../labs/default/worker_nodes.sh"),
    ),
];

/// 기본 실습의 파일과 그 내용
#[derive(Debug)]
pub struct Template {
    /// (파일 이름, 내용). 첫 번째가 k8slabfile이다
    pub files: Vec<(String, String)>,
    pub lab: Lab,
    /// 받지 못해 실행 파일에 넣어 둔 것을 사용하면 그 이유
    pub fallback: Option<String>,
}

/// 템플릿을 받는다. 받지 못하거나 이 버전의 k8slab이 읽지 못하면 넣어 둔 것을 사용한다
pub fn template(url: &str) -> Template {
    match download(url) {
        Ok(t) => t,
        Err(e) => Template {
            fallback: Some(e),
            ..builtin()
        },
    }
}

fn builtin() -> Template {
    Template {
        files: BUILTIN
            .iter()
            .map(|(n, t)| (n.to_string(), t.to_string()))
            .collect(),
        lab: lab::parse(BUILTIN[0].1).expect("넣어 둔 템플릿은 시험에서 확인했습니다"),
        fallback: None,
    }
}

/// k8slabfile을 받고 거기에 적힌 스크립트와 복사할 파일을 받는다
fn download(url: &str) -> Result<Template, String> {
    // 받지 못하면 넣어 둔 것이 있으므로 오래 기다리지 않는다
    let agent = boxes::agent(url, Duration::from_secs(5), Duration::from_secs(10))?;
    let get = |name: &str| -> Result<String, String> {
        let u = format!("{url}/{name}");
        agent
            .get(&u)
            .call()
            .and_then(|mut r| r.body_mut().read_to_string())
            .map_err(|e| format!("{u}: {}", boxes::chain(&e)))
    };
    let config = get(CONFIG)?;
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
            return Err(format!("템플릿에 사용할 수 없는 파일 이름입니다: {name:?}"));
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

/// 실행한 폴더에 둘지 새 폴더를 만들지 정한다. 홈, 루트, 임시 폴더이거나 다른 파일이 있으면 새 폴더에 둔다. `.git`처럼
/// 점으로 시작하는 것은 빼고 본다
pub fn place(cwd: &Path, home: Option<&Path>, temps: &[PathBuf]) -> Result<Place, String> {
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let here = real(cwd);
    let filled = std::fs::read_dir(cwd)
        .map_err(|e| format!("{} 읽기 실패: {e}", cwd.display()))?
        .filter_map(Result::ok)
        .any(|e| !e.file_name().to_string_lossy().starts_with('.'));
    let why = if home.is_some_and(|h| real(h) == here) {
        "홈 폴더"
    } else if here.parent().is_none() {
        "루트 폴더"
    } else if temps.iter().any(|t| real(t) == here) {
        "임시 폴더"
    } else if filled {
        "다른 파일이 있는 폴더"
    } else {
        return Ok(Place::Here);
    };
    let first = cwd.join(FOLDER);
    if first.join(CONFIG).is_file() {
        return Ok(Place::Existing(first));
    }
    let free = std::iter::once(first)
        .chain((2..).map(|i| cwd.join(format!("{FOLDER}-{i}"))))
        .find(|p| !p.exists())
        .expect("빈 이름이 나올 때까지 찾습니다");
    Ok(Place::New(free, why))
}

/// 지금 폴더에서 [`place`]
pub fn place_here(cwd: &Path) -> Result<Place, String> {
    let mut temps = vec![std::env::temp_dir()];
    if cfg!(unix) {
        temps.extend(["/tmp", "/var/tmp"].map(PathBuf::from));
    }
    place(cwd, boxes::home().as_deref(), &temps)
}

/// 파일을 적는다. 이미 있는 파일은 덮어쓰지 않는다
pub fn write(dir: &Path, t: &Template) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{} 만들기 실패: {e}", dir.display()))?;
    for (name, text) in &t.files {
        let p = dir.join(name);
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&p)
            .and_then(|mut f| f.write_all(text.as_bytes()))
            .map_err(|e| format!("{} 저장 실패: {e}", p.display()))?;
    }
    Ok(())
}

/// 만들기 전에 보여 줄 내용: 버전(`[vars]`를 주석과 함께 그대로), 필요한 자원, 둘 곳
pub fn describe(t: &Template, place: &Place) -> String {
    let mut l = vec![format!(
        "==> {}",
        t.lab.title.0.as_deref().unwrap_or("기본 실습")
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
    l.push(format!(
        "    VM {}대를 만들고 메모리 {} GB를 사용합니다.",
        t.lab.nodes.len(),
        mb.div_ceil(1024)
    ));
    let ips: Vec<String> = t
        .lab
        .nodes
        .iter()
        .filter_map(|n| n.ip.map(|i| i.to_string()))
        .collect();
    l.push(format!("    IP: {}", ips.join(", ")));
    l.push("    강의 실습과 IP가 같으므로 동시에 실행할 수 없습니다.".into());
    if let Some(e) = &t.fallback {
        l.push(String::new());
        l.push("    최신 구성을 받지 못해 k8slab에 들어 있는 구성을 사용합니다.".into());
        l.push(format!("    ({e})"));
    }
    l.push(String::new());
    match place {
        Place::New(d, why) => {
            l.push(format!("    여기는 {why}라서 새 폴더를 만들어 둡니다."));
            l.push(format!("      {}", d.display()));
        }
        Place::Here => l.push("    파일은 이 폴더에 만듭니다.".into()),
        Place::Existing(_) => {}
    }
    l.join("\n")
}

/// 안내를 보여 주고 질문의 답이 y인지 돌려준다. 입력이 터미널이 아니면 오류다
pub type Ask<'a> = &'a dyn Fn(&str, &str) -> Result<bool, String>;

/// `up`할 기본 실습을 준비하고 그 폴더를 돌려준다
pub fn for_up(place: Place, url: &str, ask: Ask, cwd: &Path) -> Result<PathBuf, String> {
    if let Place::Existing(d) = place {
        let notice = format!(
            "==> 전에 만든 기본 실습이 있습니다\n\n      {}",
            d.display()
        );
        return if ask(&notice, "이 실습을 시작하시겠습니까?")? {
            Ok(d)
        } else {
            Err("시작하지 않았습니다".into())
        };
    }
    let t = template(url);
    if !ask(&describe(&t, &place), "만들고 시작하시겠습니까?")? {
        return Err("만들지 않았습니다".into());
    }
    let dir = match place {
        Place::New(d, _) => d,
        _ => cwd.to_path_buf(),
    };
    write(&dir, &t)?;
    Ok(dir)
}

/// 기본 실습의 파일만 만들고 그 폴더를 돌려준다. 빈 폴더이면 묻지 않는다
pub fn for_init(
    place: Place,
    url: &str,
    ask: Ask,
    cwd: &Path,
) -> Result<(PathBuf, Template), String> {
    let t = template(url);
    let dir = match &place {
        Place::Existing(d) => {
            return Err(format!(
                "전에 만든 기본 실습이 있습니다: {}. 다시 만들려면 다른 폴더에서 실행하세요",
                d.display()
            ))
        }
        Place::Here => cwd.to_path_buf(),
        Place::New(d, _) => {
            if !ask(&describe(&t, &place), "만드시겠습니까?")? {
                return Err("만들지 않았습니다".into());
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

    fn server(files: &[(&str, &str)]) -> String {
        let routes: Vec<Route> = files
            .iter()
            .map(|(n, t)| Route {
                path: format!("/{n}"),
                body: t.as_bytes().to_vec(),
                ..Route::default()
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
        let t = builtin();
        let mut want = vec![CONFIG.to_string()];
        want.extend(sources(&t.lab).unwrap());
        let mut have: Vec<_> = t.files.iter().map(|f| f.0.clone()).collect();
        want.sort();
        have.sort();
        assert_eq!(have, want);
        assert_eq!(t.lab.nodes.len(), 4);
        // 강의 실습과 VM 이름이 겹치지 않는다
        assert!(t.lab.nodes.iter().all(|n| n
            .vm_name
            .as_ref()
            .unwrap()
            .ends_with("(k8slab-default)")));
    }

    #[test]
    fn downloads_the_files_the_config_names() {
        let url = server(&[(CONFIG, SMALL), ("a.sh", "echo a"), ("b.yaml", "b: 1")]);
        let t = template(&url);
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
            let t = template(&server(&[(CONFIG, cfg)]));
            let e = t.fallback.unwrap();
            assert!(e.contains(why), "{e}");
            assert_eq!(t.lab.nodes.len(), 4);
        }
    }

    #[test]
    fn chooses_where_to_put_it() {
        let d = tmp("place");
        let lab = d.join("lab");
        std::fs::create_dir_all(lab.join(".git")).unwrap();
        assert_eq!(place(&lab, None, &[]), Ok(Place::Here));
        let new = |p: &Path, why| Ok(Place::New(p.join(FOLDER), why));
        assert_eq!(place(&lab, Some(&lab), &[]), new(&lab, "홈 폴더"));
        assert_eq!(
            place(&lab, None, std::slice::from_ref(&lab)),
            new(&lab, "임시 폴더")
        );
        std::fs::write(lab.join("memo.txt"), "").unwrap();
        assert_eq!(place(&lab, None, &[]), new(&lab, "다른 파일이 있는 폴더"));
        // 이름이 있으면 다음 번호, 그 안에 기본 실습이 있으면 그것을 알린다
        std::fs::create_dir(lab.join(FOLDER)).unwrap();
        assert_eq!(
            place(&lab, None, &[]),
            Ok(Place::New(
                lab.join("k8slab-default-2"),
                "다른 파일이 있는 폴더"
            ))
        );
        std::fs::write(lab.join(FOLDER).join(CONFIG), "").unwrap();
        assert_eq!(
            place(&lab, None, &[]),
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
        assert!(for_up(Place::New(new.clone(), "홈 폴더"), &url, &no, &d).is_err());
        assert!(!new.exists());
        for s in [
            "==> 시험 9.9",
            "v = \"9.9\"  # 시험 버전",
            "VM 1대를 만들고 메모리 4 GB",
            "192.168.1.10",
            "홈 폴더라서 새 폴더",
        ] {
            assert!(shown.borrow().contains(s), "{s}: {}", shown.borrow());
        }
        let yes = |_: &str, _: &str| Ok(true);
        let got = for_up(Place::New(new.clone(), "홈 폴더"), &url, &yes, &d).unwrap();
        assert_eq!(got, new);
        assert_eq!(std::fs::read_to_string(new.join("a.sh")).unwrap(), "echo a");
        // 전에 만든 것은 덮어쓰지 않고 그대로 시작한다
        assert_eq!(
            for_up(Place::Existing(new.clone()), &url, &yes, &d).unwrap(),
            new
        );
        assert!(for_init(Place::Existing(new), &url, &yes, &d).is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn init_in_an_empty_folder_does_not_ask() {
        let d = tmp("init");
        let url = server(&[(CONFIG, SMALL), ("a.sh", "echo a"), ("b.yaml", "b: 1")]);
        let never = |_: &str, _: &str| -> Result<bool, String> { panic!("묻지 않습니다") };
        let (dir, t) = for_init(Place::Here, &url, &never, &d).unwrap();
        assert_eq!((dir.as_path(), t.files.len()), (d.as_path(), 3));
        assert!(d.join(CONFIG).is_file());
        // 있는 파일은 덮어쓰지 않는다
        assert!(for_init(Place::Here, &url, &never, &d).is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn notice_fits_in_80_columns() {
        let t = builtin();
        let d = describe(&t, &Place::Here);
        for l in d.lines() {
            assert!(crate::progress::display_width(l) <= 80, "{l}");
        }
    }
}
