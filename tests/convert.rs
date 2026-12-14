//! Vagrantfile을 k8slabfile로 옮기는 시험.
//!
//! - tests/fixtures/의 Vagrantfile마다 옮길 수 있는지. `convert`는 옮긴 결과를 다시 읽어 펼친 것이 Vagrantfile 실행
//!   결과와 같을 때만 성공한다
//! - 변수 바꿔 보기: Vagrantfile에서 `[vars]`로 옮겨진 변수의 값만 바꿔 다시 옮기면 `[vars]` 밖은 그대로여야 한다.
//!   노드 설정이 값으로 굳지 않고 변수를 참조하고 있는지 확인한다
//! - tests/golden/: 경우마다 선택한 Vagrantfile의 변환 결과를 사람이 확인해 고정해 둔 것.
//!   형식을 바꿨으면 `K8SLAB_UPDATE_GOLDEN=1 cargo test --test convert`로 다시 만들고 차이를 확인한다.

use k8slab::lab::{self, Provision};
use std::path::{Path, PathBuf};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn vagrantfiles() -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.file_name().is_some_and(|n| n == "Vagrantfile") {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    walk(&fixtures(), &mut out);
    out.sort();
    out
}

fn rel(f: &Path) -> String {
    f.parent()
        .unwrap()
        .strip_prefix(fixtures())
        .unwrap()
        .display()
        .to_string()
}

fn src(rel: &str) -> String {
    std::fs::read_to_string(fixtures().join(rel).join("Vagrantfile")).unwrap()
}

#[test]
fn every_fixture_converts() {
    let mut failures = Vec::new();
    let files = vagrantfiles();
    for f in &files {
        let s = std::fs::read_to_string(f).unwrap();
        match lab::convert(&s) {
            Ok((text, _)) => {
                let got = lab::parse(&text).unwrap();
                let (want, _) = lab::from_vagrantfile(&s).unwrap();
                if got != want {
                    let d = lab::first_diff("k8slabfile", &got, "Vagrantfile", &want);
                    failures.push(format!("{}: {}", rel(f), d.unwrap_or_default()));
                }
            }
            Err(e) => failures.push(format!("{}: {e}", rel(f))),
        }
    }
    assert!(
        failures.is_empty(),
        "{}건 실패\n{}",
        failures.len(),
        failures.join("\n")
    );
    eprintln!("{}개 모두 옮겼다", files.len());
}

/// `[vars]`의 변수 이름과 값(따옴표를 뗀 것)
fn vars_of(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut inside = false;
    for l in text.lines() {
        if l.starts_with('[') {
            inside = l == "[vars]";
            continue;
        }
        if !inside || l.starts_with('#') || l.trim().is_empty() {
            continue;
        }
        let (name, rest) = l.split_once(" = ").unwrap();
        let value = match rest.strip_prefix('"') {
            Some(r) => r[..r.find('"').unwrap()].to_string(),
            None => rest.split_whitespace().next().unwrap().to_string(),
        };
        out.push((name.to_string(), value));
    }
    out
}

/// 바꿔 볼 값. 정수는 1~9 안에서 1 늘리거나 줄인다(10이 되면 "192.168.1.10#{i}"가 IP가 아니게 된다).
/// IPv4 주소는 마지막 자리를 200으로, 그 밖의 문자열은 숫자를 모두 1씩 올린다(버전 잘라내기 결과도 바뀌게)
fn changed(v: &str) -> String {
    if let Ok(n) = v.parse::<i64>() {
        return (if n < 9 { n + 1 } else { n - 1 }).to_string();
    }
    let parts: Vec<_> = v.split('.').collect();
    if parts.len() == 4 && parts.iter().all(|p| p.parse::<u8>().is_ok()) {
        let last = if parts[3] == "200" { "201" } else { "200" };
        return format!("{}.{}.{}.{last}", parts[0], parts[1], parts[2]);
    }
    v.chars()
        .map(|c| match c.to_digit(10) {
            Some(d) => char::from_digit((d + 1) % 10, 10).unwrap(),
            None => c,
        })
        .collect()
}

/// Vagrantfile 최상위의 `이름 = 값` 줄에서 값만 바꾼다
fn with_value(src: &str, name: &str, new: &str) -> String {
    let mut done = false;
    let out: Vec<String> = src
        .lines()
        .map(|l| {
            let t = l.trim_start();
            let rest = t.strip_prefix(name).map(str::trim_start);
            match rest.and_then(|r| r.strip_prefix('=')) {
                Some(r) if !done && !r.starts_with('=') => {
                    done = true;
                    let r = r.trim_start();
                    let indent = &l[..l.len() - t.len()];
                    let (value, tail) = match r.chars().next() {
                        Some(q @ ('\'' | '"')) => {
                            let end = r[1..].find(q).unwrap() + 2;
                            (format!("{q}{new}{q}"), &r[end..])
                        }
                        _ => {
                            let end = r.find(|c: char| !c.is_ascii_digit()).unwrap_or(r.len());
                            (new.to_string(), &r[end..])
                        }
                    };
                    format!("{indent}{name} = {value}{tail}")
                }
                _ => l.to_string(),
            }
        })
        .collect();
    assert!(done, "{name}의 대입 줄을 찾지 못했다");
    out.join("\n") + "\n"
}

fn after_vars(text: &str) -> &str {
    &text[text.find("\n[lab]").unwrap()..]
}

#[test]
fn variables_drive_the_nodes() {
    let mut failures = Vec::new();
    let mut checked = 0;
    for f in vagrantfiles() {
        let s = std::fs::read_to_string(&f).unwrap();
        let (text, _) = lab::convert(&s).unwrap();
        for (name, value) in vars_of(&text) {
            let mutated = with_value(&s, &name, &changed(&value));
            checked += 1;
            match lab::convert(&mutated) {
                Ok((t2, _)) if after_vars(&t2) == after_vars(&text) => {}
                Ok(_) => failures.push(format!(
                    "{}: {name}를 바꾸면 [vars] 밖이 달라진다(값이 굳어 있다)",
                    rel(&f)
                )),
                Err(e) => failures.push(format!("{}: {name}를 바꾸면 옮기지 못한다: {e}", rel(&f))),
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    eprintln!("변수 {checked}개를 바꿔 보았다");
}

/// 골든 파일로 고정한 Vagrantfile과 선택한 이유
const GOLDEN: &[(&str, &str)] = &[
    (
        "_Lecture_k8s_starter.kit/ch2/2.3",
        "강의의 기본 모양(N 반복이 count가 된다)",
    ),
    (
        "_Book_k8sInfra/ch7/7.5.3/add-node4",
        "if i == 4가 있는 반복을 펼쳐 적고 N은 값으로 적는다. 스크립트가 다른 폴더(../../7.1.1)에 있다",
    ),
    (
        "_Book_k8sInfra/app/C.kubespray",
        "if n == 1이 있는 cp 반복은 펼치고 워커 반복은 count로 둔다. file provision",
    ),
    ("_Lecture_k8s_learning.kit/A/A.029/kwok", "env 값 안의 $PATH"),
    (
        "_Lecture_prom_learning.kit/ch6/6.3/1.vagrantup-harbor",
        "ARCH 분기: VirtualBox 쪽의 VM 이름과 그룹을 사용한다",
    ),
    ("_Book_k8sInfra/ch2/2.1.3", "define 없는 default VM"),
    (
        "_Lecture_k8s_learning.kit/X/k8s-multicontext",
        "배열 반복과 중첩 반복을 원래 순서대로 펼친다",
    ),
    (
        "_Lecture_k8s_learning.kit/X/k8s-multicontext/old-v1.23.1",
        "box_url 없이 box_version만 지정",
    ),
    (
        "_Lecture_k8s_learning.kit/ch3/3.8/add-node4-v1.35/2.4-add-node4/k8s-adv",
        "VMware 설정만 있다. ip에 변수를 그대로 사용한다",
    ),
    (
        "_Lecture_k8s_learning.kit/A/A.009/k8s-console",
        "VirtualBox 설정에 그룹이 없다",
    ),
    ("_Lecture_k8s_learning.kit/A/A.003/U", "args를 목록 없이 지정한 경우"),
    ("_Book_k8sInfra/ch2/2.2.3", "반복 횟수가 숫자(1..3)"),
];

#[test]
fn golden_files() {
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden");
    let update = std::env::var_os("K8SLAB_UPDATE_GOLDEN").is_some();
    let mut failures = Vec::new();
    for (rel, why) in GOLDEN {
        let (got, _) = lab::convert(&src(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
        let path = golden.join(rel).join("k8slabfile");
        if update {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &got).unwrap();
            continue;
        }
        match std::fs::read_to_string(&path) {
            Ok(want) if want == got => {}
            Ok(want) => {
                let max = want.lines().count().max(got.lines().count());
                let msg = match padded(&want, max)
                    .into_iter()
                    .zip(padded(&got, max))
                    .enumerate()
                    .find(|(_, (w, g))| w != g)
                {
                    Some((n, (w, g))) => {
                        format!("{}번째 줄이 다르다\n  골든: {w}\n  지금: {g}", n + 1)
                    }
                    None => "줄바꿈만 다르다".to_string(),
                };
                failures.push(format!("{rel} ({why}): 골든 파일과 {msg}"));
            }
            Err(e) => failures.push(format!("{rel}: {} 읽기 실패: {e}", path.display())),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// 줄 목록을 `max`줄로 맞춘다(짧으면 빈 줄을 붙인다)
fn padded(t: &str, max: usize) -> Vec<&str> {
    t.lines().chain(std::iter::repeat("")).take(max).collect()
}

#[test]
fn arch_branch_takes_virtualbox_values() {
    let harbor = src("_Lecture_prom_learning.kit/ch6/6.3/1.vagrantup-harbor");
    let (text, notes) = lab::convert(&harbor).unwrap();
    let lab = lab::parse(&text).unwrap();
    assert!(lab.group.is_some());
    assert!(lab.nodes.iter().all(|n| n.vm_name.is_some()));
    assert!(
        notes.iter().any(|n| n.contains("x86_64")),
        "어느 쪽 값을 사용했는지 알려야 한다"
    );
    let (_, notes) = lab::convert(&src("_Lecture_k8s_starter.kit/ch2/2.3")).unwrap();
    assert!(notes.is_empty(), "{notes:?}");
}

#[test]
fn check_reports_first_difference() {
    let (want, _) = lab::from_vagrantfile(&src("_Lecture_k8s_starter.kit/ch2/2.3")).unwrap();
    let mut got = want.clone();
    got.nodes[1].cpus = Some(4);
    let d = lab::first_diff("k8slabfile", &got, "Vagrantfile", &want).unwrap();
    assert!(d.contains(&got.nodes[1].name) && d.contains("cpus"), "{d}");

    let mut got = want.clone();
    if let Provision::Script { args, .. } = &mut got.nodes[0].provision[0] {
        args[0] = "2".into();
    }
    let d = lab::first_diff("k8slabfile", &got, "Vagrantfile", &want).unwrap();
    assert!(d.contains("provision #1"), "{d}");

    let mut got = want.clone();
    got.nodes.swap(1, 2);
    let d = lab::first_diff("k8slabfile", &got, "Vagrantfile", &want).unwrap();
    assert!(d.contains("order"), "{d}");
}

#[test]
fn rejects_what_it_cannot_carry() {
    let base = src("_Lecture_k8s_starter.kit/ch2/2.3");
    let bad = [
        (
            base.replacen(
                "auto_correct: true",
                "auto_correct: true, host_ip: \"127.0.0.1\"",
                1,
            ),
            "host_ip",
        ),
        (
            base.replacen("disabled: true", "disabled: false", 1),
            "synced folders",
        ),
        (
            base.replacen("vb.cpus = 2", "vb.cpus = 2\n        vb.gui = true", 1),
            "gui",
        ),
        (base.replacen("(1..N).each", "(1...N).each", 1), "..."),
        (base.replacen("\"cp-k8s\"", "\"cp-{k8s}\"", 1), "{"),
        (base.replacen("N = 3", "N = 3\nN = 4", 1), "reassignment"),
        (base.replacen("N = 3", "N = 3\ni = 1", 1), "count index"),
        (
            base.replacen(
                "do |config|",
                "do |config|\n  config.ssh.insert_key = false",
                1,
            ),
            "config.ssh",
        ),
        (
            base.replacen(
                "config.vm.define \"cp-k8s-#{k8s_V[0..5]}\"",
                "config.vm.define \"cp-k8s-#{k8s_V[0..5]}\", autostart: false",
                1,
            ),
            "autostart",
        ),
        (
            base.replacen("k8s_V[0..5]", "k8s_V[0...5]", 1),
            "kept in [vars]",
        ),
    ];
    for (s, what) in bad {
        let e = lab::convert(&s).unwrap_err();
        assert!(e.contains(what), "{what}: {e}");
    }
    let add_node4 = src("_Book_k8sInfra/ch7/7.5.3/add-node4").replacen("if i == 4", "if i != 4", 1);
    assert!(lab::convert(&add_node4).unwrap_err().contains("=="));
}

#[test]
fn reports_notes() {
    let notes = |rel: &str| lab::convert(&src(rel)).unwrap().1;
    // 베이그런트 기본 템플릿의 안내 주석은 이어진 묶음마다 1개로 알린다
    let n = notes("_Book_k8sInfra/ch2/2.1.3");
    assert_eq!(
        n.iter().filter(|x| x.contains("not copied")).count(),
        2,
        "{n:?}"
    );
    // ARCH와 그 바로 위 주석은 옮기지 않고 알린다
    let n = notes("_Lecture_prom_learning.kit/ch9/9.2/0.vagrantup-harbor+");
    assert!(n.iter().any(|x| x.contains("ARCH (uname -m)")), "{n:?}");
    assert!(n.iter().any(|x| x.contains("grab OS arch")), "{n:?}");
    // if 줄 끝의 주석은 옮길 곳이 없어 알린다
    let n = notes("_Book_k8sInfra/ch7/7.5.3/add-node4");
    assert!(n.iter().any(|x| x.contains("if i == 4")), "{n:?}");
}

#[test]
fn converts_crlf_and_bom_the_same() {
    let s = src("_Lecture_k8s_starter.kit/ch2/2.3");
    let windows = format!("\u{feff}{}", s.replace('\n', "\r\n"));
    assert_eq!(lab::convert(&windows).unwrap(), lab::convert(&s).unwrap());
}

#[test]
fn expands_loop_that_indexes_with_its_variable() {
    let s = r#"
ips = ["192.168.1.10", "192.168.1.11", "192.168.1.12"]
Vagrant.configure("2") do |config|
  (1..2).each do |i|
    config.vm.define "w#{i}" do |cfg|
      cfg.vm.box = "sysnet4admin/Ubuntu-k8s"
      cfg.vm.network "private_network", ip: ips[i]
    end
  end
end
"#;
    let (text, _) = lab::convert(s).unwrap();
    assert!(!text.contains("count ="), "{text}");
    assert!(text.contains("192.168.1.12"), "{text}");
}

#[test]
fn reports_comments_it_drops() {
    // VMware 줄의 주석은 VirtualBox 설정이 있으면 버리고 VM을 만들지 않은 반복의 주석은 다음 노드에 붙이지 않는다
    let s = r#"
empty = []
Vagrant.configure("2") do |config|
  # 빈 반복
  empty.each do |x|
    config.vm.define "z#{x}" do |cfg|
      cfg.vm.box = "sysnet4admin/Ubuntu-k8s"
    end
  end
  config.vm.define "a" do |cfg|
    cfg.vm.box = "sysnet4admin/Ubuntu-k8s"
    cfg.vm.provider "vmware_desktop" do |v|
      v.cpus = 4 # vmware 값
    end
    cfg.vm.provider "virtualbox" do |vb|
      vb.cpus = 2 # vbox 값
    end
  end
end
"#;
    let (text, notes) = lab::convert(s).unwrap();
    assert!(text.contains("cpus = 2  # vbox 값"), "{text}");
    assert!(
        !text.contains("빈 반복") && !text.contains("vmware 값"),
        "{text}"
    );
    assert!(notes.iter().any(|n| n.contains("빈 반복")), "{notes:?}");
    assert!(notes.iter().any(|n| n.contains("vmware 값")), "{notes:?}");
}
