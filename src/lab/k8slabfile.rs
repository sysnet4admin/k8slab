//! k8slabfile(TOML 문법)을 읽고 작성한다.
//!
//! k8slabfile은 프로그램이 아니라 데이터 파일이다. 자주 바꾸는 값을 `[vars]`에 모아 두고 노드는 `키 = 값`으로 적는다.
//! 문자열 안의 `{이름}`은 `[vars]`의 값으로 바뀐다(`placeholder.rs`). 같은 모양의 노드 여러 대는 `count`로 만들고
//! 몇 번째인지는 `{i}`로 받는다. 조건문과 반복문은 두지 않는다.
//!
//! 읽은 내용(`Template`)을 펼치면(`expand`) 실행 모델(`Lab`)이 된다. 모르는 키는 오타일 수 있으므로 오류로 알린다.
//! 파일 작성은 직접 구현한다. 키 순서, 주석, provision의 한 줄 표기를 고정하기 위해서다. 출력은 TOML 1.0 문법만 사용한다.

use super::placeholder::{self, Scope, Var};
use super::{Lab, Node, NodeView, Provision, Shown};
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::net::Ipv4Addr;
use toml::{Table, Value};

/// k8slabfile 내용. 문자열에는 자리표시자가 그대로 남아 있다
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Template {
    /// `[vars]`에 적는 줄. 파일에서 읽을 때는 주석이 사라지고 값만 남는다
    pub vars: Vec<VarLine>,
    pub lab: LabT,
    pub nodes: Vec<NodeT>,
}

/// `[vars]`의 줄 하나
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VarLine {
    /// `#`으로 시작하는 주석 줄
    Comment(String),
    Blank,
    Var {
        name: String,
        value: Var,
        /// 줄 끝 주석(`#` 포함)
        comment: Option<String>,
    },
}

/// `[lab]`
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LabT {
    pub box_name: String,
    pub box_url: Option<String>,
    pub box_version: Option<String>,
    pub group: Option<String>,
    /// `up` 첫 줄에 보일 실습 이름
    pub title: Option<String>,
}

/// `[[node]]` 하나. `count`가 있으면 노드 여러 대가 된다
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NodeT {
    /// `[[node]]` 위에 적는 주석 줄
    pub comments: Vec<String>,
    pub count: Option<Num>,
    pub name: String,
    pub vm_name: Option<String>,
    pub hostname: Option<String>,
    pub cpus: Option<Num>,
    pub memory: Option<Num>,
    pub ip: Option<String>,
    pub ssh_port: Option<Num>,
    pub provision: Vec<ProvT>,
    /// 노드가 끝났을 때 다른 노드가 남아 있으면 `up`이 보여 줄 안내
    pub note: Option<String>,
    /// 키 옆에 적는 주석(키 이름 → `#` 포함 주석)
    pub notes: BTreeMap<String, String>,
}

/// 정수 칸의 값. 문자열이면 자리표시자를 바꾼 뒤 정수로 읽는다(`"6010{i}"`)
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Num {
    Int(i64),
    Str(String),
}

/// provision 항목 하나. 문자열에는 자리표시자가 남아 있다
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvT {
    pub p: Provision,
    /// `up` 화면에 스크립트 이름 대신 보일 제목
    pub title: Option<String>,
    /// 보통 걸리는 시간(초). 이 PC에서 걸린 시간이 쌓이기 전에 남은 시간을 어림한다
    pub secs: Option<u32>,
    /// 줄 끝 주석(`#` 포함)
    pub comment: Option<String>,
}

/// `count`의 상한. 호스트 전용 네트워크 1개(/24)에 들어가는 VM 수다
const MAX_COUNT: i64 = 253;

/// k8slabfile 내용을 읽어 실행 모델로 펼친다
pub fn parse(src: &str) -> Result<Lab, String> {
    expand(&read(src)?)
}

/// k8slabfile 내용을 읽는다(펼치지 않는다)
pub fn read(src: &str) -> Result<Template, String> {
    // Windows 메모장이 붙이는 BOM은 건너뛴다(CRLF 줄바꿈은 TOML이 그대로 읽는다)
    let src = src.strip_prefix('\u{feff}').unwrap_or(src);
    let t: Table = toml::from_str(src).map_err(|e| format!("k8slabfile syntax error: {e}"))?;
    only_keys(&t, &["vars", "lab", "node"], "k8slabfile")?;

    let mut vars = Vec::new();
    if let Some(v) = t.get("vars") {
        for (k, val) in table(v, "[vars]")? {
            if !placeholder::valid_name(k) {
                return Err(format!(
                    "invalid name in [vars]: {k:?} (use letters, digits and _ only; i is reserved for the count index)"
                ));
            }
            let value = match val {
                Value::Integer(n) => Var::Int(*n),
                Value::String(s) => Var::Str(s.clone()),
                other => {
                    return Err(format!(
                        "[vars] {k}: must be an integer or a string (got {})",
                        other.type_str()
                    ))
                }
            };
            vars.push(VarLine::Var {
                name: k.clone(),
                value,
                comment: None,
            });
        }
    }

    let l = table(t.get("lab").ok_or("missing [lab]")?, "[lab]")?;
    only_keys(
        l,
        &["box", "box_url", "box_version", "group", "title"],
        "[lab]",
    )?;
    let lab = LabT {
        box_name: string(l.get("box"), "[lab] box")?.ok_or("missing box in [lab]")?,
        box_url: string(l.get("box_url"), "[lab] box_url")?,
        box_version: string(l.get("box_version"), "[lab] box_version")?,
        group: string(l.get("group"), "[lab] group")?,
        title: string(l.get("title"), "[lab] title")?,
    };

    let nodes = t
        .get("node")
        .ok_or("missing [[node]]")?
        .as_array()
        .ok_or("node must be a list of [[node]] tables")?
        .iter()
        .enumerate()
        .map(|(k, n)| read_node(n).map_err(|e| format!("[[node]] #{}: {e}", k + 1)))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Template { vars, lab, nodes })
}

fn read_node(v: &Value) -> Result<NodeT, String> {
    let n = table(v, "[[node]]")?;
    only_keys(
        n,
        &[
            "count",
            "name",
            "vm_name",
            "hostname",
            "cpus",
            "memory",
            "ip",
            "ssh_port",
            "provision",
            "note",
        ],
        "[[node]]",
    )?;
    let provision = match n.get("provision") {
        None => Vec::new(),
        Some(p) => p
            .as_array()
            .ok_or("provision must be an array")?
            .iter()
            .enumerate()
            .map(|(k, p)| read_provision(p).map_err(|e| format!("provision #{}: {e}", k + 1)))
            .collect::<Result<Vec<_>, _>>()?,
    };
    Ok(NodeT {
        count: num(n.get("count"), "count")?,
        name: string(n.get("name"), "name")?.ok_or("missing name")?,
        vm_name: string(n.get("vm_name"), "vm_name")?,
        hostname: string(n.get("hostname"), "hostname")?,
        cpus: num(n.get("cpus"), "cpus")?,
        memory: num(n.get("memory"), "memory")?,
        ip: string(n.get("ip"), "ip")?,
        ssh_port: num(n.get("ssh_port"), "ssh_port")?,
        provision,
        note: string(n.get("note"), "note")?,
        ..NodeT::default()
    })
}

/// provision 항목. script, inline, copy 중 정확히 1개를 지정한다
fn read_provision(v: &Value) -> Result<ProvT, String> {
    let p = table(v, "provision item")?;
    only_keys(
        p,
        &[
            "script", "inline", "copy", "to", "args", "env", "title", "secs",
        ],
        "provision item",
    )?;
    let title = string(p.get("title"), "title")?;
    let secs = match p.get("secs") {
        None => None,
        Some(v) => Some(
            v.as_integer()
                .and_then(|n| u32::try_from(n).ok())
                .filter(|n| *n > 0)
                .ok_or("secs must be a positive integer (seconds)")?,
        ),
    };
    let script = string(p.get("script"), "script")?;
    let inline = string(p.get("inline"), "inline")?;
    let copy = string(p.get("copy"), "copy")?;
    if [&script, &inline, &copy]
        .iter()
        .filter(|x| x.is_some())
        .count()
        != 1
    {
        return Err("set exactly one of script, inline and copy".into());
    }
    if copy.is_none() && p.contains_key("to") {
        return Err("to can only be used with copy".into());
    }
    if script.is_none() && (p.contains_key("args") || p.contains_key("env")) {
        return Err("args and env can only be used with script".into());
    }
    let p = if let Some(path) = script {
        let args = match p.get("args") {
            None => Vec::new(),
            Some(a) => a
                .as_array()
                .ok_or("args must be an array of strings")?
                .iter()
                .map(|x| {
                    x.as_str()
                        .map(String::from)
                        .ok_or("args must be an array of strings")
                })
                .collect::<Result<Vec<_>, _>>()?,
        };
        let mut env = BTreeMap::new();
        if let Some(e) = p.get("env") {
            for (k, v) in table(e, "env")? {
                let v = v.as_str().ok_or("env values must be strings")?;
                env.insert(k.clone(), v.to_string());
            }
        }
        Provision::Script { path, args, env }
    } else if let Some(command) = inline {
        Provision::Inline { command }
    } else {
        let source = copy.expect("checked above that exactly one of the three is set");
        let to = string(p.get("to"), "to")?.ok_or("copy requires to (the path on the guest)")?;
        Provision::Copy { source, to }
    };
    Ok(ProvT {
        p,
        title,
        secs,
        comment: None,
    })
}

/// 자리표시자를 값으로 바꾸고 `count`를 펼쳐 실행 모델을 만든다
pub fn expand(t: &Template) -> Result<Lab, String> {
    let vars: HashMap<String, Var> = t
        .vars
        .iter()
        .filter_map(|l| match l {
            VarLine::Var { name, value, .. } => Some((name.clone(), value.clone())),
            _ => None,
        })
        .collect();
    let top = Scope {
        vars: &vars,
        i: None,
    };
    let s = |v: &Option<String>, what: &str| {
        v.as_ref()
            .map(|x| placeholder::expand(x, &top).map_err(|e| format!("[lab] {what}: {e}")))
            .transpose()
    };
    let mut nodes = Vec::new();
    for (k, n) in t.nodes.iter().enumerate() {
        let at = |e: String| format!("[[node]] #{} ({}): {e}", k + 1, n.name);
        match &n.count {
            None => nodes.push(expand_node(n, &top).map_err(at)?),
            Some(c) => {
                let count = int(c, &top).map_err(|e| at(format!("count: {e}")))?;
                if count < 0 {
                    return Err(at(format!("count is negative: {count}")));
                }
                // 호스트 전용 네트워크 1개(/24)에 들어가는 수를 넘으면 오타로 본다
                if count > MAX_COUNT {
                    return Err(at(format!(
                        "count is too large: {count} (at most {MAX_COUNT})"
                    )));
                }
                for i in 1..=count {
                    let scope = Scope {
                        vars: &vars,
                        i: Some(i),
                    };
                    nodes.push(expand_node(n, &scope).map_err(at)?);
                }
            }
        }
    }
    let lab = Lab {
        box_name: s(&Some(t.lab.box_name.clone()), "box")?.unwrap_or_default(),
        box_url: s(&t.lab.box_url, "box_url")?,
        box_version: s(&t.lab.box_version, "box_version")?,
        group: s(&t.lab.group, "group")?,
        nodes,
        title: Shown(s(&t.lab.title, "title")?),
    };
    lab.validate()?;
    Ok(lab)
}

fn expand_node(n: &NodeT, scope: &Scope) -> Result<Node, String> {
    let s = |v: &Option<String>| {
        v.as_ref()
            .map(|x| placeholder::expand(x, scope))
            .transpose()
    };
    let ip = match s(&n.ip)? {
        None => None,
        Some(v) => Some(
            v.parse::<Ipv4Addr>()
                .map_err(|_| format!("ip is not an IPv4 address: {v:?}"))?,
        ),
    };
    let int_of = |v: &Option<Num>, what: &str| -> Result<Option<i64>, String> {
        v.as_ref()
            .map(|x| int(x, scope).map_err(|e| format!("{what}: {e}")))
            .transpose()
    };
    let u32_of = |v: Option<i64>, what: &str| {
        v.map(|x| u32::try_from(x).map_err(|_| format!("{what}: out of range: {x}")))
            .transpose()
    };
    let ssh_port = int_of(&n.ssh_port, "ssh_port")?
        .map(|x| u16::try_from(x).map_err(|_| format!("ssh_port is not a port number: {x}")))
        .transpose()?;
    let provision = n
        .provision
        .iter()
        .map(|p| expand_provision(&p.p, scope))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Node {
        name: placeholder::expand(&n.name, scope)?,
        vm_name: s(&n.vm_name)?,
        hostname: s(&n.hostname)?,
        cpus: u32_of(int_of(&n.cpus, "cpus")?, "cpus")?,
        memory: u32_of(int_of(&n.memory, "memory")?, "memory")?,
        ip,
        ssh_port,
        provision,
        view: Shown(NodeView {
            note: s(&n.note)?,
            steps: n
                .provision
                .iter()
                .map(|p| Ok((s(&p.title)?, p.secs)))
                .collect::<Result<_, String>>()?,
        }),
    })
}

fn expand_provision(p: &Provision, scope: &Scope) -> Result<Provision, String> {
    let e = |x: &String| placeholder::expand(x, scope);
    Ok(match p {
        Provision::Script { path, args, env } => Provision::Script {
            path: e(path)?,
            args: args.iter().map(e).collect::<Result<_, _>>()?,
            env: env
                .iter()
                .map(|(k, v)| Ok((k.clone(), e(v)?)))
                .collect::<Result<_, String>>()?,
        },
        Provision::Inline { command } => Provision::Inline {
            command: e(command)?,
        },
        Provision::Copy { source, to } => Provision::Copy {
            source: e(source)?,
            to: e(to)?,
        },
    })
}

fn int(v: &Num, scope: &Scope) -> Result<i64, String> {
    match v {
        Num::Int(n) => Ok(*n),
        Num::Str(s) => placeholder::expand_int(s, scope),
    }
}

/// 내용을 k8slabfile로 작성한다. 다시 읽으면 같은 내용(주석 제외)이 나온다
pub fn write(t: &Template) -> String {
    let mut s = String::new();
    s.push_str(
        "# k8slab config file (TOML). k8slab reads this file first even if a Vagrantfile is in the same folder.\n",
    );
    let has_vars = t.vars.iter().any(|l| matches!(l, VarLine::Var { .. }));
    s.push_str("# Created from the Vagrantfile (k8slab convert).");
    if has_vars {
        s.push_str(" Changing a value in [vars] changes the node settings that use it.");
    }
    s.push('\n');
    if !t.vars.is_empty() {
        s.push('\n');
        if has_vars {
            s.push_str("[vars]\n");
        }
        for l in &t.vars {
            match l {
                VarLine::Comment(c) => {
                    let _ = writeln!(s, "{c}");
                }
                VarLine::Blank => s.push('\n'),
                VarLine::Var {
                    name,
                    value,
                    comment,
                } => {
                    let v = match value {
                        Var::Int(n) => n.to_string(),
                        Var::Str(x) => quote(x),
                    };
                    line(&mut s, name, &v, comment.as_deref());
                }
            }
        }
    }
    s.push_str("\n[lab]\n");
    line(&mut s, "box", &quote(&t.lab.box_name), None);
    opt(&mut s, "box_url", &t.lab.box_url, None);
    opt(&mut s, "box_version", &t.lab.box_version, None);
    opt(&mut s, "group", &t.lab.group, None);
    opt(&mut s, "title", &t.lab.title, None);
    for n in &t.nodes {
        s.push('\n');
        for c in &n.comments {
            let _ = writeln!(s, "{c}");
        }
        s.push_str("[[node]]\n");
        let note = |k: &str| n.notes.get(k).map(String::as_str);
        if let Some(c) = &n.count {
            line(&mut s, "count", &num_text(c), Some(INDEX_NOTE));
        }
        line(&mut s, "name", &quote(&n.name), note("name"));
        opt(&mut s, "vm_name", &n.vm_name, note("vm_name"));
        opt(&mut s, "hostname", &n.hostname, note("hostname"));
        for (k, v) in [("cpus", &n.cpus), ("memory", &n.memory)] {
            if let Some(v) = v {
                line(&mut s, k, &num_text(v), note(k));
            }
        }
        opt(&mut s, "ip", &n.ip, note("ip"));
        if let Some(v) = &n.ssh_port {
            line(&mut s, "ssh_port", &num_text(v), note("ssh_port"));
        }
        if !n.provision.is_empty() {
            s.push_str("provision = [\n");
            for p in &n.provision {
                let mut one = provision_inline(&p.p);
                one.truncate(one.len() - 2);
                if let Some(t) = &p.title {
                    let _ = write!(one, ", title = {}", quote(t));
                }
                if let Some(n) = p.secs {
                    let _ = write!(one, ", secs = {n}");
                }
                let _ = write!(s, "  {one} }},");
                if let Some(c) = &p.comment {
                    let _ = write!(s, "  {c}");
                }
                s.push('\n');
            }
            s.push_str("]\n");
        }
        opt(&mut s, "note", &n.note, None);
    }
    s
}

/// `count` 줄에 붙이는 설명. Vagrantfile에서는 `(1..N).each do |i|`가 `i`를 정하지만 k8slabfile에는 그 줄이 없어서, 처음 보는
/// 사람은 `[vars]`에 없는 `{i}`가 어디서 왔는지 알 수 없다
const INDEX_NOTE: &str = "# {i} is the VM number: 1, 2, 3, ...";

fn line(s: &mut String, k: &str, v: &str, comment: Option<&str>) {
    let _ = write!(s, "{k} = {v}");
    if let Some(c) = comment {
        let _ = write!(s, "  {c}");
    }
    s.push('\n');
}

fn opt(s: &mut String, k: &str, v: &Option<String>, comment: Option<&str>) {
    if let Some(v) = v {
        line(s, k, &quote(v), comment);
    }
}

fn num_text(v: &Num) -> String {
    match v {
        Num::Int(n) => n.to_string(),
        Num::Str(x) => quote(x),
    }
}

/// provision 항목 1개를 k8slabfile의 한 줄 표기로 만든다. `convert --check`의 차이 설명에도 사용한다.
pub(super) fn provision_inline(p: &Provision) -> String {
    let mut parts = Vec::new();
    match p {
        Provision::Script { path, args, env } => {
            parts.push(format!("script = {}", quote(path)));
            if !args.is_empty() {
                let a: Vec<_> = args.iter().map(|x| quote(x)).collect();
                parts.push(format!("args = [{}]", a.join(", ")));
            }
            if !env.is_empty() {
                let e: Vec<_> = env
                    .iter()
                    .map(|(k, v)| format!("{} = {}", key(k), quote(v)))
                    .collect();
                parts.push(format!("env = {{ {} }}", e.join(", ")));
            }
        }
        Provision::Inline { command } => parts.push(format!("inline = {}", quote(command))),
        Provision::Copy { source, to } => {
            parts.push(format!("copy = {}", quote(source)));
            parts.push(format!("to = {}", quote(to)));
        }
    }
    format!("{{ {} }}", parts.join(", "))
}

/// TOML 기본 문자열(큰따옴표)로 표기한다
fn quote(v: &str) -> String {
    let mut out = String::with_capacity(v.len() + 2);
    out.push('"');
    for c in v.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 || c == '\u{7f}' => {
                let _ = write!(out, "\\u{:04X}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// 맨 키(A-Z, a-z, 0-9, _, -)로 표기할 수 없으면 따옴표로 감싼다
fn key(k: &str) -> String {
    let bare = !k.is_empty()
        && k.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if bare {
        k.to_string()
    } else {
        quote(k)
    }
}

fn table<'a>(v: &'a Value, what: &str) -> Result<&'a Table, String> {
    v.as_table()
        .ok_or_else(|| format!("{what}: must be a table"))
}

fn string(v: Option<&Value>, what: &str) -> Result<Option<String>, String> {
    match v {
        None => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(other) => Err(format!(
            "{what}: must be a string (got {})",
            other.type_str()
        )),
    }
}

fn num(v: Option<&Value>, what: &str) -> Result<Option<Num>, String> {
    match v {
        None => Ok(None),
        Some(Value::Integer(n)) => Ok(Some(Num::Int(*n))),
        Some(Value::String(s)) => Ok(Some(Num::Str(s.clone()))),
        Some(other) => Err(format!(
            "{what}: must be an integer or a string (got {})",
            other.type_str()
        )),
    }
}

fn only_keys(t: &Table, allowed: &[&str], what: &str) -> Result<(), String> {
    for k in t.keys() {
        if !allowed.contains(&k.as_str()) {
            return Err(format!(
                "unknown key in {what}: {k} (allowed keys: {})",
                allowed.join(", ")
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
[vars]
N = 2
k8s_V = "1.35.0-1.1"

[lab]
box = "sysnet4admin/Ubuntu-k8s"
group = "/k8s-U{k8s_V[0..5]}"

[[node]]
name = "cp-k8s-{k8s_V[0..5]}"
ip = "192.168.1.10"
ssh_port = 60010
provision = [
  { script = "a.sh", args = ["{N}", "{k8s_V[0..3]}"], env = { PATH = "$PATH:/usr/local/bin" } },
  { inline = "echo \"hi\"" },
  { copy = "b.sh", to = "/tmp/b.sh" },
]

[[node]]
count = "{N}"
name = "w{i}-k8s"
cpus = 1
ip = "192.168.1.10{i}"
ssh_port = "6010{i}"
"#;

    #[test]
    fn reads_and_expands() {
        let lab = parse(SAMPLE).unwrap();
        assert_eq!(lab.group.as_deref(), Some("/k8s-U1.35.0"));
        let names: Vec<_> = lab.nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["cp-k8s-1.35.0", "w1-k8s", "w2-k8s"]);
        assert_eq!(lab.nodes[2].ssh_port, Some(60102));
        match &lab.nodes[0].provision[0] {
            Provision::Script { args, .. } => assert_eq!(args, &["2", "1.35"]),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn writes_back_the_same_content() {
        let t = read(SAMPLE).unwrap();
        assert_eq!(read(&write(&t)).unwrap(), t);
    }

    /// 화면용 키는 읽고 다시 쓰지만 실습 환경을 비교할 때는 보지 않는다
    #[test]
    fn view_keys_are_shown_but_not_compared() {
        let src = SAMPLE
            .replace("group =", "title = \"실습 {k8s_V[0..3]}\"\ngroup =")
            .replace(
                "{ inline = \"echo \\\"hi\\\"\" }",
                "{ inline = \"echo \\\"hi\\\"\", title = \"인사\", secs = 3 }",
            )
            .replace(
                "name = \"cp-k8s-{k8s_V[0..5]}\"",
                "name = \"cp-k8s-{k8s_V[0..5]}\"\nnote = \"{N}대가 남았습니다\"",
            );
        let t = read(&src).unwrap();
        assert_eq!(read(&write(&t)).unwrap(), t);
        let lab = parse(&src).unwrap();
        assert_eq!(lab.title.0.as_deref(), Some("실습 1.35"));
        let v = &lab.nodes[0].view.0;
        assert_eq!(v.note.as_deref(), Some("2대가 남았습니다"));
        assert_eq!(v.steps[1], (Some("인사".into()), Some(3)));
        assert_eq!(lab, parse(SAMPLE).unwrap());
        assert!(err(&src.replace("secs = 3", "secs = 0")).contains("secs"));
    }

    #[test]
    fn reads_crlf_and_bom() {
        let windows = format!("\u{feff}{}", SAMPLE.replace('\n', "\r\n"));
        assert_eq!(parse(&windows).unwrap(), parse(SAMPLE).unwrap());
    }

    #[test]
    fn quotes_special_characters() {
        let mut t = read(SAMPLE).unwrap();
        t.nodes[0].provision = vec![ProvT {
            p: Provision::Script {
                path: "x.sh".into(),
                args: vec!["a\"b\\c\nd\u{1}".into()],
                env: [("A B".to_string(), "\t".to_string())].into(),
            },
            title: None,
            secs: None,
            comment: None,
        }];
        assert_eq!(read(&write(&t)).unwrap(), t);
    }

    fn err(src: &str) -> String {
        parse(src).unwrap_err()
    }

    #[test]
    fn rejects_unknown_key() {
        let e = err(&SAMPLE.replace("ssh_port = 60010", "ssh_prot = 60010"));
        assert!(e.contains("ssh_prot"), "{e}");
    }

    #[test]
    fn rejects_bad_provision() {
        let both = SAMPLE.replace(
            r#"{ inline = "echo \"hi\"" }"#,
            r#"{ inline = "x", script = "y" }"#,
        );
        assert!(err(&both).contains("exactly one"));
        let no_to = SAMPLE.replace(r#", to = "/tmp/b.sh""#, "");
        assert!(err(&no_to).contains("to"));
        let inline_args = SAMPLE.replace(
            r#"{ inline = "echo \"hi\"" }"#,
            r#"{ inline = "x", args = ["1"] }"#,
        );
        assert!(err(&inline_args).contains("args"));
    }

    #[test]
    fn rejects_bad_values() {
        assert!(err(&SAMPLE.replace("192.168.1.10\"", "192.168.1\"")).contains("IPv4"));
        assert!(err(&SAMPLE.replace("/k8s-U", "k8s-U")).contains("start with /"));
        assert!(err("[lab]\nbox = \"b\"\n").contains("[[node]]"));
        assert!(
            err(&SAMPLE.replace("sysnet4admin/Ubuntu-k8s", "sysnet4admin/CentOS-k8s"))
                .contains("unsupported box")
        );
        assert!(err(&SAMPLE.replace("N = 2", "i = 2")).contains("i is reserved"));
        assert!(err(&SAMPLE.replace("cp-k8s-{k8s_V[0..5]}", "cp-{i}")).contains("count"));
        assert!(err(&SAMPLE.replace("\"6010{i}\"", "\"601{k8s_V}\"")).contains("not an integer"));
        assert!(
            err(&SAMPLE.replace("count = \"{N}\"", "count = 1\ncount2 = 1")).contains("count2")
        );
    }

    #[test]
    fn count_bounds() {
        let nodes = |src: &str| parse(src).map(|l| l.nodes.len());
        assert_eq!(nodes(&SAMPLE.replace("N = 2", "N = 0")), Ok(1));
        assert!(err(&SAMPLE.replace("N = 2", "N = -1")).contains("negative"));
        assert!(err(&SAMPLE.replace("count = \"{N}\"", "count = -1")).contains("negative"));
        assert!(err(&SAMPLE.replace("N = 2", "N = 30000000")).contains("too large"));
    }

    #[test]
    fn names_the_problem() {
        assert!(err(&SAMPLE.replace("\"w{i}-k8s\"", "\"w{i-k8s\"")).contains('}'));
        assert!(err(&SAMPLE.replace("\"w{i}-k8s\"", "\"awk {print 1}\""))
            .contains("cannot contain a literal {"));
        assert!(err(&SAMPLE.replace("group =", "grup =")).contains("grup"));
        assert!(err(&SAMPLE.replace("{ copy = ", "{ cpy = \"x\", copy = ")).contains("cpy"));
        assert!(err(&format!("extra = 1\n{SAMPLE}")).contains("extra"));
    }
}
