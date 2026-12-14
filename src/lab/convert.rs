//! Vagrantfile을 k8slabfile로 옮긴다(`k8slab convert`). 호환 기능이라 Vagrantfile 해석을 지울 때 이 파일도 같이 지운다.
//!
//! 실행 결과가 아니라 구문 트리를 보고 옮긴다. 그래야 Vagrantfile의 변수가 `[vars]`에 남고 노드 설정이 그 변수를 참조한다.
//! - 최상위의 정수, 문자열 변수 → `[vars]`. 이름은 Vagrantfile과 같게 둔다
//! - `config.vm.define` → `[[node]]`
//! - `(1..N).each` 안에 define 1개만 있는 반복 → `count`와 `{i}`
//! - 그 밖의 반복(배열 반복, 중첩 반복, 반복 변수로 조건을 거는 반복) → 노드를 하나씩 펼쳐 적는다. 이 반복에 사용한 변수와
//!   배열 변수는 `[vars]`에 두지 않고 값을 직접 적는다. `[vars]`에 남기면 값을 바꿔도 노드가 따라 바뀌지 않기 때문이다
//! - `if ARCH == "arm64"`(VMware와 VirtualBox 설정을 선택하는 분기): arm64와 x86_64로 각각 옮긴 뒤 합친다. k8slab은
//!   arm64와 x86_64 모두 VirtualBox를 사용하므로 한쪽에만 있는 VM 이름과 그룹은 있는 쪽 값을 사용한다
//! - 주석: 변수를 정의한 부분에 있는 주석, 노드 위 주석, 설정 줄 끝 주석을 옮긴다. 옮기지 못한 주석은 알린다
//!
//! 옮긴 결과는 다시 읽어 펼친 것이 Vagrantfile 실행 결과(`from_vagrantfile`)와 같을 때만 돌려준다.

use super::k8slabfile::{self, LabT, NodeT, Num, ProvT, Template, VarLine};
use super::placeholder::Var;
use super::{first_diff, from_vagrantfile, Provision};
use crate::vagrantfile::{self, Block, Expr, Stmt, StrSeg};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Vagrantfile 내용을 k8slabfile 내용으로 옮긴다. 돌려주는 문자열 목록은 사용자에게 알릴 내용이다.
pub fn convert(src: &str) -> Result<(String, Vec<String>), String> {
    let src = vagrantfile::normalize(src);
    // 기준이 되는 실행 결과를 먼저 구한다. 아키텍처마다 다른 설정은 여기서 더 자세히 알린다
    let (want, _) = from_vagrantfile(&src)?;
    let prog = vagrantfile::ast(&src)?;
    let top = Top::read(&prog)?;
    let lines: Vec<&str> = src.lines().collect();

    let mut arm = Pass::new(&top, "arm64", &lines);
    arm.run().map_err(|e| format!("[arm64] {e}"))?;
    let mut x86 = Pass::new(&top, "x86_64", &lines);
    x86.run().map_err(|e| format!("[x86_64] {e}"))?;
    let mut used: HashSet<usize> = arm.used.union(&x86.used).copied().collect();
    let (arm_t, x86_t) = (arm.template()?, x86.template()?);
    let (mut t, mut notes, dropped) = merge(arm_t, x86_t)?;
    for n in dropped {
        used.remove(&n);
    }
    t.vars = var_lines(&top, &lines, &mut used, &mut notes)?;
    notes.extend(unused_comments(&lines, &used));

    let text = k8slabfile::write(&t);
    let got = k8slabfile::parse(&text)
        .map_err(|e| format!("failed to read back the converted k8slabfile (k8slab bug): {e}"))?;
    if let Some(d) = first_diff("k8slabfile", &got, "Vagrantfile", &want) {
        return Err(format!(
            "the converted k8slabfile does not expand to the same result as the Vagrantfile (k8slab bug). {d}"
        ));
    }
    Ok((text, notes))
}

/// 정적으로 계산한 값
#[derive(Debug, Clone, PartialEq)]
enum Val {
    Int(i64),
    Str(String),
    List(Vec<Val>),
}

impl Val {
    /// k8slabfile 문자열에 직접 적을 값. `{`는 값 참조의 시작으로 읽히므로 적을 수 없다
    fn text(&self) -> Result<String, String> {
        let s = match self {
            Val::Int(n) => n.to_string(),
            Val::Str(s) => s.clone(),
            Val::List(_) => return Err("an array cannot be put in a string".into()),
        };
        if s.contains('{') {
            return Err(format!("value {s:?} contains {{ and cannot be converted"));
        }
        Ok(s)
    }
}

/// 최상위 변수와 `Vagrant.configure` 블록
struct Top<'a> {
    values: HashMap<String, Val>,
    /// `` `uname -m` ``을 담은 변수. 조건에만 사용할 수 있다
    arch_var: Option<String>,
    config: String,
    body: &'a [Stmt],
    configure_line: usize,
    /// `[vars]`에 두지 않고 값을 직접 적는 변수
    inlined: HashSet<String>,
}

impl<'a> Top<'a> {
    fn read(prog: &'a [Stmt]) -> Result<Self, String> {
        let mut values = HashMap::new();
        let mut arch_var = None;
        let mut configure = None;
        for s in prog {
            match s {
                Stmt::Assign(name, e) => {
                    if values.contains_key(name) || arch_var.as_ref() == Some(name) {
                        return Err(format!("variable {name}: reassignment cannot be converted"));
                    }
                    if name == "i" {
                        return Err(
                            "variable name i cannot be converted because k8slabfile uses i as the count index".into(),
                        );
                    }
                    if is_uname(e) {
                        arch_var = Some(name.clone());
                    } else {
                        let v = literal(e).map_err(|m| format!("variable {name}: {m}"))?;
                        values.insert(name.clone(), v);
                    }
                }
                Stmt::Expr(Expr::Call {
                    recv: Some(r),
                    name,
                    block: Some(b),
                    line,
                    ..
                }) if name == "configure" && matches!(&**r, Expr::Var(v) if v == "Vagrant") => {
                    if configure.is_some() {
                        return Err("Vagrant.configure appears more than once".into());
                    }
                    let config = b
                        .params
                        .first()
                        .ok_or("the Vagrant.configure block has no parameter")?;
                    configure = Some((config.clone(), b.body.as_slice(), *line));
                }
                _ => {
                    return Err(
                        "only variable definitions and Vagrant.configure can be converted at the top level".into(),
                    )
                }
            }
        }
        let (config, body, configure_line) = configure.ok_or("Vagrant.configure not found")?;
        let mut top = Top {
            values,
            arch_var,
            config,
            body,
            configure_line,
            inlined: HashSet::new(),
        };
        for (k, v) in &top.values {
            if matches!(v, Val::List(_)) {
                top.inlined.insert(k.clone());
            }
        }
        let mut inlined = HashSet::new();
        for s in body {
            top.classify(s, false, &mut inlined);
        }
        top.inlined.extend(inlined);
        Ok(top)
    }

    /// 펼쳐 적어야 하는 반복을 찾아 그 반복이 사용하는 변수를 모은다
    fn classify(&self, s: &Stmt, expanded: bool, out: &mut HashSet<String>) {
        match s {
            Stmt::Expr(Expr::Call {
                recv: Some(r),
                name,
                block: Some(b),
                ..
            }) if name == "each" => {
                if !expanded && self.countable(r, b).is_some() {
                    return;
                }
                self.vars_in(r, out);
                for x in &b.body {
                    self.classify(x, true, out);
                }
            }
            Stmt::Expr(Expr::Call { block: Some(b), .. }) => {
                for x in &b.body {
                    self.classify(x, expanded, out);
                }
            }
            Stmt::If {
                branches,
                otherwise,
            } => {
                for (c, body) in branches {
                    if self.arch_cond(c).is_none() {
                        self.vars_in(c, out);
                    }
                    for x in body {
                        self.classify(x, expanded, out);
                    }
                }
                for x in otherwise.iter().flatten() {
                    self.classify(x, expanded, out);
                }
            }
            _ => {}
        }
    }

    /// `(1..N).each do |i| config.vm.define ... end`처럼 count로 옮길 수 있으면 (범위 끝, 반복 변수, define)
    fn countable<'b>(&self, recv: &'b Expr, b: &'b Block) -> Option<(&'b Expr, &'b str, &'b Expr)> {
        let Expr::Range(start, end, false) = recv else {
            return None;
        };
        if !matches!(**start, Expr::Int(1)) {
            return None;
        }
        let end_ok = match &**end {
            Expr::Int(_) => true,
            e => var_name(e).is_some_and(|v| matches!(self.values.get(v), Some(Val::Int(_)))),
        };
        let [param] = b.params.as_slice() else {
            return None;
        };
        let [Stmt::Expr(def)] = b.body.as_slice() else {
            return None;
        };
        // 반복 변수를 인덱스나 잘라내기에 사용하면(`ips[i]`) {i}로 옮길 수 없으므로 펼쳐 적는다
        if !end_ok || !is_define(def) || self.has_plain_if(def) || indexes_with(def, param) {
            return None;
        }
        Some((end, param, def))
    }

    /// ARCH 조건이 아닌 if가 들어 있는지
    fn has_plain_if(&self, e: &Expr) -> bool {
        fn stmts(top: &Top, body: &[Stmt]) -> bool {
            body.iter().any(|s| match s {
                Stmt::If {
                    branches,
                    otherwise,
                } => {
                    branches
                        .iter()
                        .any(|(c, b)| top.arch_cond(c).is_none() || stmts(top, b))
                        || otherwise.as_deref().is_some_and(|b| stmts(top, b))
                }
                Stmt::Expr(e) => top.has_plain_if(e),
                _ => false,
            })
        }
        match e {
            Expr::Call { block: Some(b), .. } => stmts(self, &b.body),
            _ => false,
        }
    }

    fn vars_in(&self, e: &Expr, out: &mut HashSet<String>) {
        if let Some(v) = var_name(e) {
            if self.values.contains_key(v) {
                out.insert(v.to_string());
            }
        }
        match e {
            Expr::Range(a, b, _) | Expr::Index(a, b) | Expr::Eq(a, b, _) => {
                self.vars_in(a, out);
                self.vars_in(b, out);
            }
            Expr::Str(segs) => {
                for s in segs {
                    if let StrSeg::Expr(x) = s {
                        self.vars_in(x, out);
                    }
                }
            }
            Expr::Array(items) => items.iter().for_each(|x| self.vars_in(x, out)),
            _ => {}
        }
    }

    /// `ARCH == "arm64"`이면 비교하는 값("arm64")
    fn arch_cond<'b>(&self, c: &'b Expr) -> Option<&'b str> {
        let arch = self.arch_var.as_deref()?;
        let Expr::Eq(a, b, false) = c else {
            return None;
        };
        let lit = |e: &'b Expr| match e {
            Expr::Str(segs) => match segs.as_slice() {
                [StrSeg::Lit(s)] => Some(s.as_str()),
                _ => None,
            },
            _ => None,
        };
        match (var_name(a), var_name(b)) {
            (Some(v), _) if v == arch => lit(b),
            (_, Some(v)) if v == arch => lit(a),
            _ => None,
        }
    }

    /// `[vars]`에 남는 변수인지
    fn kept(&self, v: &str) -> bool {
        !self.inlined.contains(v) && matches!(self.values.get(v), Some(Val::Int(_) | Val::Str(_)))
    }
}

/// VM 1대를 옮기는 동안 모으는 값
#[derive(Default)]
struct Acc {
    node: NodeT,
    box_name: Option<String>,
    box_url: Option<String>,
    box_version: Option<String>,
    group: Option<String>,
    vb: bool,
    vb_cpus: Option<Num>,
    vb_memory: Option<Num>,
    vm_cpus: Option<Num>,
    vm_memory: Option<Num>,
    /// 키 옆에 붙일 주석(키, 주석, 줄 번호)
    notes: Vec<(String, String, usize)>,
    /// VMware 설정 줄의 주석. VirtualBox 설정이 있으면 버린다
    vm_notes: Vec<(String, String, usize)>,
    /// 이 노드에 옮긴 주석의 줄 번호
    lines: HashSet<usize>,
}

/// 아키텍처 하나로 옮기기
struct Pass<'a> {
    top: &'a Top<'a>,
    arch: &'static str,
    lines: &'a [&'a str],
    /// 옮긴 주석의 줄 번호
    used: HashSet<usize>,
    /// 펼치는 반복의 변수와 지금 값
    binds: Vec<(String, Val)>,
    /// count로 옮기는 반복의 변수(`{i}`가 된다)
    count_var: Option<String>,
    /// 다음 노드 위에 붙일 주석(반복 위의 주석)
    pending: Vec<String>,
    /// 다음 노드에 옮길 주석의 줄 번호(지금 만드는 노드 포함)
    cur: HashSet<usize>,
    accs: Vec<Acc>,
}

impl<'a> Pass<'a> {
    fn new(top: &'a Top<'a>, arch: &'static str, lines: &'a [&'a str]) -> Self {
        Pass {
            top,
            arch,
            lines,
            used: HashSet::new(),
            binds: Vec::new(),
            count_var: None,
            pending: Vec::new(),
            cur: HashSet::new(),
            accs: Vec::new(),
        }
    }

    fn run(&mut self) -> Result<(), String> {
        let body = self.top.body;
        fn has_node(s: &Stmt) -> bool {
            match s {
                Stmt::Expr(e) => {
                    is_define(e)
                        || matches!(e, Expr::Call { name, block: Some(_), .. } if name == "each")
                }
                Stmt::If {
                    branches,
                    otherwise,
                } => {
                    branches.iter().any(|(_, b)| b.iter().any(has_node))
                        || otherwise.iter().flatten().any(has_node)
                }
                _ => false,
            }
        }
        if body.iter().any(has_node) {
            for s in body {
                self.top_stmt(s)?;
            }
        } else {
            // define 없이 config.vm에 바로 설정하면 베이그런트처럼 "default" VM 1대다
            let config = self.top.config.clone();
            let mut acc = Acc::default();
            acc.node.name = "default".into();
            for s in body {
                self.vm_stmt(s, &config, &mut acc)?;
            }
            self.finish(acc);
        }
        Ok(())
    }

    fn top_stmt(&mut self, s: &Stmt) -> Result<(), String> {
        match s {
            Stmt::Expr(e) if is_define(e) => self.define(e, None),
            Stmt::Expr(Expr::Call {
                recv: Some(r),
                name,
                block: Some(b),
                line,
                ..
            }) if name == "each" => {
                let comments = self.comments_above(*line);
                self.pending.extend(comments);
                self.note_line(*line);
                if self.binds.is_empty() {
                    if let Some((end, param, def)) = self.top.countable(r, b) {
                        self.check_param(param)?;
                        let count = self.num(end)?;
                        self.count_var = Some(param.to_string());
                        let r = self.define(def, Some(count));
                        self.count_var = None;
                        return r;
                    }
                }
                let [param] = b.params.as_slice() else {
                    return Err("an each block must have exactly one parameter".into());
                };
                self.check_param(param)?;
                for item in self.items(r)? {
                    self.binds.push((param.clone(), item));
                    for x in &b.body {
                        self.top_stmt(x)?;
                    }
                    self.binds.pop();
                }
                // VM을 만들지 않은 반복(빈 범위 등)의 주석은 다음 노드에 붙이지 않고 알림으로 남긴다
                if !self.pending.is_empty() {
                    self.pending.clear();
                    for n in std::mem::take(&mut self.cur) {
                        self.used.remove(&n);
                    }
                }
                Ok(())
            }
            Stmt::If {
                branches,
                otherwise,
            } => {
                for x in self.choose(branches, otherwise)? {
                    self.top_stmt(x)?;
                }
                Ok(())
            }
            other => {
                let at = match other {
                    Stmt::AttrAssign { line, .. } | Stmt::Expr(Expr::Call { line, .. }) => {
                        format!("line {line}: ")
                    }
                    _ => String::new(),
                };
                Err(format!(
                    "{at}only define and each loops can be converted inside Vagrant.configure (settings such as config.ssh cannot be converted)"
                ))
            }
        }
    }

    fn define(&mut self, e: &Expr, count: Option<Num>) -> Result<(), String> {
        let Expr::Call {
            args,
            kwargs,
            block: Some(b),
            line,
            ..
        } = e
        else {
            unreachable!("checked by is_define")
        };
        if !kwargs.is_empty() {
            return Err("define options (such as autostart) cannot be converted".into());
        }
        let [name] = args.as_slice() else {
            return Err("define must have exactly one name".into());
        };
        let [param] = b.params.as_slice() else {
            return Err("a define block must have exactly one parameter".into());
        };
        let mut acc = Acc::default();
        acc.node.comments = std::mem::take(&mut self.pending);
        acc.node.comments.extend(self.comments_above(*line));
        acc.node.count = count;
        acc.node.name = self.text(name)?;
        let mut notes = std::mem::take(&mut acc.notes);
        self.note(&mut notes, "name", *line);
        acc.notes = notes;
        for s in &b.body {
            self.vm_stmt(s, param, &mut acc)
                .map_err(|m| format!("VM {} (line {line}): {m}", acc.node.name))?;
        }
        self.finish(acc);
        Ok(())
    }

    fn finish(&mut self, mut acc: Acc) {
        let vm_notes = std::mem::take(&mut acc.vm_notes);
        if acc.vb {
            acc.node.cpus = acc.vb_cpus.take();
            acc.node.memory = acc.vb_memory.take();
            // 사용하지 않는 VMware 설정 줄의 주석은 알림으로 남긴다
            for (_, _, n) in vm_notes {
                self.used.remove(&n);
                self.cur.remove(&n);
            }
        } else {
            acc.node.cpus = acc.vm_cpus.take();
            acc.node.memory = acc.vm_memory.take();
            acc.notes.extend(vm_notes);
        }
        for (k, c, _) in std::mem::take(&mut acc.notes) {
            acc.node.notes.entry(k).or_insert(c);
        }
        acc.lines = std::mem::take(&mut self.cur);
        self.accs.push(acc);
    }

    /// `cfg.vm.*` 문장 하나
    fn vm_stmt(&mut self, s: &Stmt, p: &str, acc: &mut Acc) -> Result<(), String> {
        match s {
            Stmt::AttrAssign {
                recv,
                attr,
                value,
                line,
            } if is_vm(recv, p) => {
                let v = self.text(value)?;
                let (slot, key) = match attr.as_str() {
                    "box" => (&mut acc.box_name, "box"),
                    "box_url" => (&mut acc.box_url, "box_url"),
                    "box_version" => (&mut acc.box_version, "box_version"),
                    "host_name" | "hostname" => (&mut acc.node.hostname, "hostname"),
                    other => return Err(format!("vm.{other} cannot be converted")),
                };
                if slot.replace(v).is_some() {
                    return Err(format!("{key} is set twice"));
                }
                if key == "hostname" {
                    self.note(&mut acc.notes, "hostname", *line);
                }
                Ok(())
            }
            Stmt::Expr(Expr::Call {
                recv: Some(r),
                name,
                args,
                kwargs,
                block,
                line,
            }) if is_vm(r, p) => match name.as_str() {
                "provider" => {
                    let kind = args.first().map(|a| self.text(a)).transpose()?;
                    let b = block.as_ref().ok_or("provider has no block")?;
                    let [vb] = b.params.as_slice() else {
                        return Err("a provider block must have exactly one parameter".into());
                    };
                    match kind.as_deref() {
                        Some("virtualbox") => {
                            acc.vb = true;
                            for x in &b.body {
                                self.provider_stmt(x, vb, true, acc)?;
                            }
                        }
                        Some("vmware_desktop") => {
                            for x in &b.body {
                                self.provider_stmt(x, vb, false, acc)?;
                            }
                        }
                        other => return Err(format!("unsupported provider: {other:?}")),
                    }
                    Ok(())
                }
                "network" => self.network(args, kwargs, *line, acc),
                "synced_folder" => {
                    let off = kwargs
                        .iter()
                        .any(|(k, v)| k == "disabled" && matches!(v, Expr::Bool(true)));
                    if !off || kwargs.len() != 1 {
                        return Err(
                            "synced folders (synced_folder) cannot be converted; only disabled: true is accepted"
                                .into(),
                        );
                    }
                    Ok(())
                }
                "provision" => {
                    let p = self.provision(args, kwargs)?;
                    let comment = self.trailing(*line);
                    acc.node.provision.push(ProvT {
                        p,
                        title: None,
                        secs: None,
                        comment,
                    });
                    Ok(())
                }
                other => Err(format!("vm.{other} cannot be converted")),
            },
            Stmt::If {
                branches,
                otherwise,
            } => {
                for x in self.choose(branches, otherwise)? {
                    self.vm_stmt(x, p, acc)?;
                }
                Ok(())
            }
            _ => Err(
                "only vm settings (box, provider, network, provision and so on) can be converted"
                    .into(),
            ),
        }
    }

    /// provider 블록의 문장 하나. VMware 설정은 VirtualBox 설정이 없을 때 CPU와 메모리만 사용한다
    fn provider_stmt(
        &mut self,
        s: &Stmt,
        vb: &str,
        virtualbox: bool,
        acc: &mut Acc,
    ) -> Result<(), String> {
        match s {
            Stmt::AttrAssign {
                recv,
                attr,
                value,
                line,
            } if var_name(recv) == Some(vb) => {
                let n = |pass: &mut Self| pass.num(value);
                match (attr.as_str(), virtualbox) {
                    ("name", true) => {
                        acc.node.vm_name = Some(self.text(value)?);
                        self.note(&mut acc.notes, "vm_name", *line);
                    }
                    ("cpus", true) => {
                        if acc.vb_cpus.replace(n(self)?).is_some() {
                            return Err("cpus is set twice".into());
                        }
                        self.note(&mut acc.notes, "cpus", *line);
                    }
                    ("memory", true) => {
                        if acc.vb_memory.replace(n(self)?).is_some() {
                            return Err("memory is set twice".into());
                        }
                        self.note(&mut acc.notes, "memory", *line);
                    }
                    ("cpus", false) => {
                        if acc.vm_cpus.replace(n(self)?).is_some() {
                            return Err("cpus is set twice".into());
                        }
                        self.note(&mut acc.vm_notes, "cpus", *line);
                    }
                    ("memory", false) => {
                        if acc.vm_memory.replace(n(self)?).is_some() {
                            return Err("memory is set twice".into());
                        }
                        self.note(&mut acc.vm_notes, "memory", *line);
                    }
                    ("gui", false) => {}
                    (other, _) => return Err(format!("provider: {other} cannot be converted")),
                }
                Ok(())
            }
            Stmt::Expr(Expr::Call {
                recv: Some(r),
                name,
                args,
                ..
            }) if name == "customize" && var_name(r) == Some(vb) && virtualbox => {
                let [Expr::Array(items)] = args.as_slice() else {
                    return Err("customize must take exactly one list".into());
                };
                match items.as_slice() {
                    [a, Expr::Sym(id), c, g]
                        if self.text(a)? == "modifyvm"
                            && id == "id"
                            && self.text(c)? == "--groups" =>
                    {
                        if acc.group.replace(self.text(g)?).is_some() {
                            return Err("--groups appears more than once".into());
                        }
                        Ok(())
                    }
                    _ => Err("only modifyvm --groups can be converted in customize".into()),
                }
            }
            Stmt::If {
                branches,
                otherwise,
            } => {
                for x in self.choose(branches, otherwise)? {
                    self.provider_stmt(x, vb, virtualbox, acc)?;
                }
                Ok(())
            }
            _ => Err("this setting in the provider block cannot be converted".into()),
        }
    }

    fn network(
        &mut self,
        args: &[Expr],
        kwargs: &[(String, Expr)],
        line: usize,
        acc: &mut Acc,
    ) -> Result<(), String> {
        let [kind] = args else {
            return Err("network must have exactly one type".into());
        };
        match self.text(kind)?.as_str() {
            "private_network" => {
                let [(k, ip)] = kwargs else {
                    return Err("only ip can be converted for private_network".into());
                };
                if k != "ip" {
                    return Err(format!("private_network: {k} cannot be converted"));
                }
                if acc.node.ip.replace(self.text(ip)?).is_some() {
                    return Err("only one private_network can be converted".into());
                }
                self.note(&mut acc.notes, "ip", line);
            }
            "forwarded_port" => {
                let mut host = None;
                for (k, v) in kwargs {
                    match k.as_str() {
                        "guest" if matches!(v, Expr::Int(22)) => {}
                        "guest" => {
                            return Err(
                                "only port forwarding for guest port 22 (SSH) can be converted"
                                    .into(),
                            )
                        }
                        "host" => host = Some(self.num(v)?),
                        "auto_correct" => {}
                        "id" if self.text(v)? == "ssh" => {}
                        other => {
                            return Err(format!("forwarded_port: {other} cannot be converted"))
                        }
                    }
                }
                let host = host.ok_or("forwarded_port has no host")?;
                if acc.node.ssh_port.replace(host).is_some() {
                    return Err("more than one SSH port forwarding is defined".into());
                }
                self.note(&mut acc.notes, "ssh_port", line);
            }
            other => return Err(format!("unsupported network: {other}")),
        }
        Ok(())
    }

    fn provision(&mut self, args: &[Expr], kwargs: &[(String, Expr)]) -> Result<Provision, String> {
        let [kind] = args else {
            return Err("provision must have exactly one type".into());
        };
        let get = |k: &str| kwargs.iter().find(|(n, _)| n == k).map(|(_, v)| v);
        match self.text(kind)?.as_str() {
            "shell" => {
                for (k, _) in kwargs {
                    if !["path", "inline", "args", "env"].contains(&k.as_str()) {
                        return Err(format!("shell provision: {k} cannot be converted"));
                    }
                }
                match (get("path"), get("inline")) {
                    (Some(path), None) => {
                        let args = match get("args") {
                            None => Vec::new(),
                            Some(Expr::Array(items)) => items
                                .iter()
                                .map(|x| self.text(x))
                                .collect::<Result<_, _>>()?,
                            // 베이그런트는 목록이 아닌 args를 그대로 셸에 넘긴다. 공백이 있으면 뜻이 달라진다
                            Some(one) => {
                                let v = self.text(one)?;
                                // [vars] 변수를 그대로 넘기면 지금 값에 공백이 있는지도 본다
                                let value = var_name(one)
                                    .and_then(|n| self.top.values.get(n))
                                    .and_then(|x| x.text().ok());
                                if v.contains(char::is_whitespace)
                                    || value.is_some_and(|x| x.contains(char::is_whitespace))
                                {
                                    return Err(format!(
                                        "args with spaces given without a list cannot be converted: {v:?}"
                                    ));
                                }
                                vec![v]
                            }
                        };
                        let mut env = BTreeMap::new();
                        if let Some(e) = get("env") {
                            let Expr::Hash(pairs) = e else {
                                return Err("env must be a hash".into());
                            };
                            for (k, v) in pairs {
                                let k = match k {
                                    Expr::Sym(s) => s.clone(),
                                    other => self.text(other)?,
                                };
                                env.insert(k, self.text(v)?);
                            }
                        }
                        Ok(Provision::Script {
                            path: self.text(path)?,
                            args,
                            env,
                        })
                    }
                    (None, Some(inline)) => {
                        if get("args").is_some() || get("env").is_some() {
                            return Err("args or env with inline cannot be converted".into());
                        }
                        Ok(Provision::Inline {
                            command: self.text(inline)?,
                        })
                    }
                    _ => Err("shell provision needs exactly one of path and inline".into()),
                }
            }
            "file" => {
                for (k, _) in kwargs {
                    if !["source", "destination"].contains(&k.as_str()) {
                        return Err(format!("file provision: {k} cannot be converted"));
                    }
                }
                let source = get("source").ok_or("file provision has no source")?;
                let to = get("destination").ok_or("file provision has no destination")?;
                Ok(Provision::Copy {
                    source: self.text(source)?,
                    to: self.text(to)?,
                })
            }
            other => Err(format!("unsupported provision: {other}")),
        }
    }

    /// 조건문에서 실행할 쪽. ARCH 조건은 지금 아키텍처로, 그 밖의 조건은 펼치는 반복의 값으로 정한다
    fn choose<'s>(
        &self,
        branches: &'s [(Expr, Vec<Stmt>)],
        otherwise: &'s Option<Vec<Stmt>>,
    ) -> Result<&'s [Stmt], String> {
        for (c, body) in branches {
            let yes = match self.top.arch_cond(c) {
                Some(lit) => lit == self.arch,
                None => {
                    let Expr::Eq(a, b, false) = c else {
                        return Err("only == comparisons can be converted in conditions".into());
                    };
                    self.eval(a)? == self.eval(b)?
                }
            };
            if yes {
                return Ok(body);
            }
        }
        Ok(otherwise.as_deref().unwrap_or(&[]))
    }

    /// 문자열 칸의 값을 k8slabfile 문자열로 옮긴다(`[vars]` 변수는 `{이름}`이 된다)
    fn text(&self, e: &Expr) -> Result<String, String> {
        match e {
            Expr::Str(segs) => {
                let mut out = String::new();
                for s in segs {
                    match s {
                        StrSeg::Lit(t) => {
                            if t.contains('{') {
                                return Err(format!(
                                    "strings containing {{ cannot be converted: {t:?}"
                                ));
                            }
                            out.push_str(t);
                        }
                        StrSeg::Expr(x) => out.push_str(&self.piece(x)?),
                    }
                }
                Ok(out)
            }
            _ => self.piece(e),
        }
    }

    /// 식 1개를 자리표시자나 값으로 옮긴다
    fn piece(&self, e: &Expr) -> Result<String, String> {
        if let Some(v) = var_name(e) {
            if self.count_var.as_deref() == Some(v) {
                return Ok("{i}".into());
            }
            if let Some((_, val)) = self.binds.iter().rev().find(|(n, _)| n == v) {
                return val.text();
            }
            if self.top.arch_var.as_deref() == Some(v) {
                return Err(format!(
                    "{v} (uname -m) can be used only in ARCH conditions"
                ));
            }
            if self.top.kept(v) {
                return Ok(format!("{{{v}}}"));
            }
            return self
                .top
                .values
                .get(v)
                .ok_or_else(|| format!("undefined name: {v}"))?
                .text();
        }
        match e {
            Expr::Int(n) => Ok(n.to_string()),
            Expr::Index(base, idx) => {
                if let (Some(v), Expr::Range(a, b, false)) = (var_name(base), &**idx) {
                    if let (Expr::Int(a), Expr::Int(b), true) = (&**a, &**b, self.top.kept(v)) {
                        if *a >= 0 && *b >= 0 && matches!(self.top.values.get(v), Some(Val::Str(_)))
                        {
                            return Ok(format!("{{{v}[{a}..{b}]}}"));
                        }
                    }
                }
                self.eval(e)?.text()
            }
            _ => Err("this expression cannot be converted (only variables, slices and indexes are converted)".into()),
        }
    }

    /// 정수 칸의 값. 정수가 아니면 문자열로 옮기고 펼칠 때 정수로 읽는다
    fn num(&self, e: &Expr) -> Result<Num, String> {
        if let Expr::Int(n) = e {
            return Ok(Num::Int(*n));
        }
        let t = self.text(e)?;
        Ok(match t.parse::<i64>() {
            Ok(n) if t.chars().all(|c| c.is_ascii_digit()) => Num::Int(n),
            _ => Num::Str(t),
        })
    }

    /// 펼치는 반복의 값과 직접 적는 변수만으로 식을 계산한다. `[vars]`에 남는 변수는 계산하지 않는다(값이 굳는다)
    fn eval(&self, e: &Expr) -> Result<Val, String> {
        if let Some(v) = var_name(e) {
            if let Some((_, val)) = self.binds.iter().rev().find(|(n, _)| n == v) {
                return Ok(val.clone());
            }
            if self.top.kept(v) {
                return Err(format!(
                    "variable {v}: kept in [vars], so it cannot be converted in this form (string slices are converted only as {v}[number..number])"
                ));
            }
            if self.count_var.as_deref() == Some(v) {
                return Err(format!(
                    "cannot fix the value of loop variable {v} (k8slab bug)"
                ));
            }
            return self
                .top
                .values
                .get(v)
                .cloned()
                .ok_or_else(|| format!("undefined name: {v}"));
        }
        match e {
            Expr::Int(n) => Ok(Val::Int(*n)),
            Expr::Str(_) => Ok(Val::Str(
                literal_str(e).ok_or("strings with expressions cannot be evaluated")?,
            )),
            Expr::Index(base, idx) => match (self.eval(base)?, &**idx) {
                (Val::List(items), i) => match self.eval(i)? {
                    Val::Int(k) => usize::try_from(k)
                        .ok()
                        .and_then(|k| items.get(k).cloned())
                        .ok_or_else(|| format!("index {k} is out of range")),
                    _ => Err("an array index must be an integer".into()),
                },
                _ => Err("this index cannot be converted".into()),
            },
            _ => Err("this expression cannot be evaluated".into()),
        }
    }

    /// 펼치는 반복의 값 목록
    fn items(&self, recv: &Expr) -> Result<Vec<Val>, String> {
        match recv {
            Expr::Range(a, b, false) => match (self.eval(a)?, self.eval(b)?) {
                (Val::Int(a), Val::Int(b)) => Ok((a..=b).map(Val::Int).collect()),
                _ => Err("both ends of a range must be integers".into()),
            },
            Expr::Range(_, _, true) => Err("exclusive ranges (...) cannot be converted".into()),
            e => match self.eval(e)? {
                Val::List(items) => Ok(items),
                _ => Err("each can be converted only on a range or an array".into()),
            },
        }
    }

    fn check_param(&self, p: &str) -> Result<(), String> {
        if self.top.values.contains_key(p) {
            return Err(format!(
                "loop variable {p} has the same name as a top-level variable"
            ));
        }
        Ok(())
    }

    /// 줄 위의 주석 묶음(빈 줄은 건너뛴다). 이미 옮긴 주석과 변수 정의 부분은 넘지 않는다
    fn comments_above(&mut self, line: usize) -> Vec<String> {
        let mut out = Vec::new();
        let mut k = line.saturating_sub(1);
        while k > self.top.configure_line {
            let l = self.lines[k - 1];
            if l.trim().is_empty() && out.is_empty() {
                k -= 1;
                continue;
            }
            if !l.trim_start().starts_with('#') || self.used.contains(&k) {
                break;
            }
            out.push(clean(l.trim()));
            self.used.insert(k);
            self.cur.insert(k);
            k -= 1;
        }
        out.reverse();
        out
    }

    fn trailing(&mut self, line: usize) -> Option<String> {
        if self.used.contains(&line) {
            return None;
        }
        let c = trailing_comment(self.lines.get(line.wrapping_sub(1))?)?;
        self.used.insert(line);
        self.cur.insert(line);
        Some(c)
    }

    fn note(&mut self, notes: &mut Vec<(String, String, usize)>, key: &str, line: usize) {
        if let Some(c) = self.trailing(line) {
            notes.push((key.to_string(), c, line));
        }
    }

    fn note_line(&mut self, line: usize) {
        if let Some(c) = self.trailing(line) {
            self.pending.push(c);
        }
    }

    /// 모은 노드로 내용을 만든다. box와 그룹은 모든 노드에서 같아야 `[lab]`에 둘 수 있다.
    /// 노드마다 옮긴 주석의 줄 번호도 돌려준다
    fn template(&mut self) -> Result<(Template, Vec<HashSet<usize>>), String> {
        let accs = std::mem::take(&mut self.accs);
        let first = accs.first().ok_or("no VMs are defined")?;
        let key = |a: &Acc| {
            (
                a.box_name.clone(),
                a.box_url.clone(),
                a.box_version.clone(),
                a.group.clone(),
            )
        };
        let k0 = key(first);
        for a in &accs[1..] {
            if key(a) != k0 {
                let what = if (a.box_name.clone(), a.box_url.clone(), a.box_version.clone())
                    != (k0.0.clone(), k0.1.clone(), k0.2.clone())
                {
                    "box settings"
                } else {
                    "VirtualBox groups"
                };
                return Err(format!(
                    "{what} differ between VMs: {} and {}",
                    first.node.name, a.node.name
                ));
            }
        }
        let (box_name, box_url, box_version, group) = k0;
        let lines = accs.iter().map(|a| a.lines.clone()).collect();
        let t = Template {
            vars: Vec::new(),
            lab: LabT {
                box_name: box_name.ok_or("box is missing")?,
                box_url,
                box_version,
                group,
                title: None,
            },
            nodes: accs.into_iter().map(|a| a.node).collect(),
        };
        Ok((t, lines))
    }
}

/// 아키텍처 하나로 옮긴 내용과 노드마다 옮긴 주석의 줄 번호
type Pair = (Template, Vec<HashSet<usize>>);

/// arm64와 x86_64로 옮긴 결과를 합친다. 한쪽에만 있는 VM 이름과 그룹은 있는 쪽 값을 사용하고 그 밖의 차이는 오류다.
/// 주석은 VM 이름이 있는 쪽(VirtualBox 설정이 있는 쪽)의 것을 사용하고 버린 쪽에만 있던 주석의 줄 번호를 돌려준다
fn merge(arm: Pair, x86: Pair) -> Result<(Template, Vec<String>, HashSet<usize>), String> {
    let ((mut arm, arm_lines), (mut x86, x86_lines)) = (arm, x86);
    let mut dropped = HashSet::new();
    let mut notes = Vec::new();
    let mut fill =
        |what: &str, a: &mut Option<String>, x: &mut Option<String>| match (a.as_ref(), x.as_ref())
        {
            (None, Some(v)) => {
                notes.push(format!(
                    "the arm64 result has no {what}; using the x86_64 value: {v}"
                ));
                *a = x.clone();
            }
            (Some(v), None) => {
                notes.push(format!(
                    "the x86_64 result has no {what}; using the arm64 value: {v}"
                ));
                *x = a.clone();
            }
            _ => {}
        };
    fill("VirtualBox group", &mut arm.lab.group, &mut x86.lab.group);
    if arm.nodes.len() != x86.nodes.len() {
        return Err("the number of VMs differs between arm64 and x86_64".into());
    }
    for (k, (a, x)) in arm.nodes.iter_mut().zip(x86.nodes.iter_mut()).enumerate() {
        let x86_side = a.vm_name.is_none() && x.vm_name.is_some();
        let what = format!("VM name for {}", a.name);
        fill(&what, &mut a.vm_name, &mut x.vm_name);
        let strip = |n: &NodeT| NodeT {
            comments: Vec::new(),
            notes: BTreeMap::new(),
            provision: n
                .provision
                .iter()
                .map(|p| ProvT {
                    p: p.p.clone(),
                    title: p.title.clone(),
                    secs: p.secs,
                    comment: None,
                })
                .collect(),
            ..n.clone()
        };
        if strip(a) != strip(x) {
            return Err(format!(
                "VM {} has different settings on arm64 and x86_64 and cannot be merged",
                a.name
            ));
        }
        // 설정이 같음을 확인한 뒤 주석만 VirtualBox 쪽에서 가져온다
        let (keep, lose) = if x86_side {
            a.comments = x.comments.clone();
            a.notes = x.notes.clone();
            for (p, q) in a.provision.iter_mut().zip(&x.provision) {
                p.comment = q.comment.clone();
            }
            (&x86_lines[k], &arm_lines[k])
        } else {
            (&arm_lines[k], &x86_lines[k])
        };
        dropped.extend(lose.difference(keep).copied());
    }
    if arm.lab.group != x86.lab.group {
        return Err("the VirtualBox group differs between arm64 and x86_64".into());
    }
    if arm.lab != x86.lab {
        return Err("box settings differ between arm64 and x86_64".into());
    }
    Ok((arm, notes, dropped))
}

/// `[vars]`에 적는 줄. `Vagrant.configure` 위에서 변수를 정의한 부분을 주석과 함께 옮긴다
fn var_lines(
    top: &Top,
    lines: &[&str],
    used: &mut HashSet<usize>,
    notes: &mut Vec<String>,
) -> Result<Vec<VarLine>, String> {
    // (줄, 주석 줄이면 그 줄 번호)
    let mut out: Vec<(VarLine, Option<usize>)> = Vec::new();
    let mut seen = HashSet::new();
    let end = top.configure_line.saturating_sub(1).min(lines.len());
    let mut k = 0;
    while k < end {
        let l = lines[k];
        let t = l.trim();
        if is_modeline(l) {
            used.insert(k + 1);
        } else if t.is_empty() {
            out.push((VarLine::Blank, None));
        } else if t.starts_with('#') {
            out.push((VarLine::Comment(clean(t)), Some(k + 1)));
            used.insert(k + 1);
        } else if let Some(name) = assigned_name(t) {
            // 여러 줄에 걸친 값(배열)은 괄호가 닫힐 때까지 건너뛴다
            let mut last = k;
            let mut depth = bracket_depth(l);
            while depth > 0 && last + 1 < end {
                last += 1;
                depth += bracket_depth(lines[last]);
            }
            if top.kept(name) {
                if let Some(v) = top.values.get(name) {
                    let value = match v {
                        Val::Int(n) => Var::Int(*n),
                        Val::Str(s) => Var::Str(s.clone()),
                        Val::List(_) => unreachable!("arrays are not kept in [vars]"),
                    };
                    let comment = trailing_comment(l);
                    if comment.is_some() {
                        used.insert(k + 1);
                    }
                    out.push((
                        VarLine::Var {
                            name: name.to_string(),
                            value,
                            comment,
                        },
                        None,
                    ));
                    seen.insert(name.to_string());
                }
            } else if top.arch_var.as_deref() == Some(name) {
                // 바로 위의 주석(빈 줄 없이 붙은 것)은 ARCH를 설명하므로 함께 빼고 알림에 남긴다
                while let Some((VarLine::Comment(_), Some(n))) = out.last() {
                    used.remove(n);
                    out.pop();
                }
                notes.push(format!(
                    "{name} (uname -m) was not converted: k8slab uses VirtualBox on every architecture"
                ));
            } else if top.values.contains_key(name) {
                out.push((
                    VarLine::Comment(format!(
                        "# {name}: written directly into the nodes instead of [vars]"
                    )),
                    None,
                ));
            }
            k = last;
        }
        k += 1;
    }
    // 한 줄에 여러 문장을 적는 등 원문에서 정의 줄을 찾지 못한 변수는 옮기지 않는다
    if let Some(n) = top
        .values
        .keys()
        .find(|n| top.kept(n) && !seen.contains(*n))
    {
        return Err(format!(
            "variable {n}: could not find the line that defines it (define one variable per line)"
        ));
    }
    // 앞뒤 빈 줄을 지우고 이어진 빈 줄은 1줄로 줄인다
    let mut tidy: Vec<VarLine> = Vec::new();
    for (l, _) in out {
        if l == VarLine::Blank && matches!(tidy.last(), None | Some(VarLine::Blank)) {
            continue;
        }
        tidy.push(l);
    }
    while tidy.last() == Some(&VarLine::Blank) {
        tidy.pop();
    }
    Ok(tidy)
}

/// 옮기지 않은 주석을 알린다. 빈 줄만 사이에 둔 주석 줄은 1개로 묶는다
fn unused_comments(lines: &[&str], used: &HashSet<usize>) -> Vec<String> {
    let mut runs: Vec<(usize, usize, usize)> = Vec::new(); // (처음 줄, 마지막 줄, 주석 줄 수)
    for (k, l) in lines.iter().enumerate() {
        let n = k + 1;
        if comment_of(l).is_none() || used.contains(&n) || is_modeline(l) {
            continue;
        }
        let joined = runs
            .last_mut()
            .filter(|(_, last, _)| lines[*last..k].iter().all(|x| x.trim().is_empty()));
        match joined {
            Some(r) => {
                r.1 = n;
                r.2 += 1;
            }
            None => runs.push((n, n, 1)),
        }
    }
    runs.into_iter()
        .map(|(a, b, cnt)| {
            let first = lines[a - 1].trim();
            if cnt == 1 {
                format!("comment not copied (line {a}): {first}")
            } else {
                format!("comments not copied (lines {a}-{b}, {cnt} lines): {first} ...")
            }
        })
        .collect()
}

fn literal(e: &Expr) -> Result<Val, String> {
    match e {
        Expr::Int(n) => Ok(Val::Int(*n)),
        Expr::Str(_) => literal_str(e).map(Val::Str).ok_or_else(|| {
            "strings with expressions cannot be converted as variable values".into()
        }),
        Expr::Array(items) => Ok(Val::List(
            items.iter().map(literal).collect::<Result<_, _>>()?,
        )),
        _ => Err("only integers, strings and arrays can be converted as values".into()),
    }
}

fn literal_str(e: &Expr) -> Option<String> {
    let Expr::Str(segs) = e else { return None };
    let mut out = String::new();
    for s in segs {
        match s {
            StrSeg::Lit(t) => out.push_str(t),
            StrSeg::Expr(_) => return None,
        }
    }
    Some(out)
}

/// `` `uname -m`.strip! ``(대상 Vagrantfile이 아키텍처를 읽는 모양)
fn is_uname(e: &Expr) -> bool {
    matches!(e, Expr::Call { recv: Some(r), name, args, .. }
        if name == "strip!" && args.is_empty() && matches!(&**r, Expr::Backtick(c) if c.trim() == "uname -m"))
}

/// 변수 참조이면 그 이름. 처음 대입한 변수는 인자 없는 호출로 읽히기도 한다
fn var_name(e: &Expr) -> Option<&str> {
    match e {
        Expr::Var(v) => Some(v),
        Expr::Call {
            recv: None,
            name,
            args,
            kwargs,
            block: None,
            ..
        } if args.is_empty() && kwargs.is_empty() => Some(name),
        _ => None,
    }
}

/// 식 안(블록 포함)의 어느 식이든 `f`가 참이면 참
fn any_expr(e: &Expr, f: &mut dyn FnMut(&Expr) -> bool) -> bool {
    if f(e) {
        return true;
    }
    match e {
        Expr::Index(a, b) | Expr::Range(a, b, _) | Expr::Eq(a, b, _) | Expr::Add(a, b) => {
            any_expr(a, f) || any_expr(b, f)
        }
        Expr::Not(a) => any_expr(a, f),
        Expr::Str(segs) => segs.iter().any(|s| match s {
            StrSeg::Expr(x) => any_expr(x, &mut *f),
            StrSeg::Lit(_) => false,
        }),
        Expr::Array(items) => items.iter().any(|x| any_expr(x, &mut *f)),
        Expr::Hash(pairs) => pairs
            .iter()
            .any(|(k, v)| any_expr(k, &mut *f) || any_expr(v, &mut *f)),
        Expr::Call {
            recv,
            args,
            kwargs,
            block,
            ..
        } => {
            recv.as_deref().is_some_and(|r| any_expr(r, &mut *f))
                || args.iter().any(|x| any_expr(x, &mut *f))
                || kwargs.iter().any(|(_, v)| any_expr(v, &mut *f))
                || block
                    .as_ref()
                    .is_some_and(|b| b.body.iter().any(|s| any_stmt(s, &mut *f)))
        }
        _ => false,
    }
}

fn any_stmt(s: &Stmt, f: &mut dyn FnMut(&Expr) -> bool) -> bool {
    match s {
        Stmt::Expr(e) | Stmt::Assign(_, e) => any_expr(e, f),
        Stmt::AttrAssign { recv, value, .. } => any_expr(recv, f) || any_expr(value, f),
        Stmt::If {
            branches,
            otherwise,
        } => {
            branches
                .iter()
                .any(|(c, b)| any_expr(c, &mut *f) || b.iter().any(|s| any_stmt(s, &mut *f)))
                || otherwise.iter().flatten().any(|s| any_stmt(s, &mut *f))
        }
    }
}

/// define 안에서 반복 변수를 인덱스나 잘라내기에 사용하는지(`ips[i]`, `v[0..i]`)
fn indexes_with(def: &Expr, param: &str) -> bool {
    let is_param = |x: &Expr| var_name(x) == Some(param);
    any_expr(def, &mut |e| match e {
        Expr::Index(a, b) => any_expr(a, &mut |x| is_param(x)) || any_expr(b, &mut |x| is_param(x)),
        _ => false,
    })
}

fn is_define(e: &Expr) -> bool {
    matches!(e, Expr::Call { name, block: Some(_), .. } if name == "define")
}

/// `cfg.vm`인지
fn is_vm(e: &Expr, p: &str) -> bool {
    matches!(e, Expr::Call { recv: Some(r), name, args, .. } if name == "vm" && args.is_empty() && var_name(r) == Some(p))
}

fn is_modeline(l: &str) -> bool {
    let t = l.trim();
    t.starts_with("# -*-") || t.starts_with("# vi:") || t.starts_with("# vim:")
}

/// 줄 전체가 주석이거나 줄 끝에 주석이 있으면 그 주석
fn comment_of(l: &str) -> Option<String> {
    let t = l.trim_start();
    if t.starts_with('#') {
        return Some(clean(t.trim_end()));
    }
    trailing_comment(l)
}

/// Ruby 줄 끝의 주석(`#`부터, 끝 공백 제외). 문자열과 `#{...}` 안의 `#`은 주석이 아니다
fn trailing_comment(l: &str) -> Option<String> {
    comment_start(l).map(|p| clean(l[p..].trim_end()))
}

/// 주석이 시작하는 바이트 위치
fn comment_start(l: &str) -> Option<usize> {
    let (mut single, mut double, mut interp) = (false, false, 0usize);
    let mut it = l.char_indices().peekable();
    while let Some((p, ch)) = it.next() {
        if single {
            if ch == '\\' {
                it.next();
            } else if ch == '\'' {
                single = false;
            }
        } else if double && interp == 0 {
            if ch == '\\' {
                it.next();
            } else if ch == '#' && it.peek().map(|x| x.1) == Some('{') {
                interp = 1;
                it.next();
            } else if ch == '"' {
                double = false;
            }
        } else if interp > 0 {
            if ch == '{' {
                interp += 1;
            } else if ch == '}' {
                interp -= 1;
            }
        } else {
            match ch {
                '\'' => single = true,
                '"' => double = true,
                '#' => return Some(p),
                _ => {}
            }
        }
    }
    None
}

/// 주석에 든 제어 문자(탭 제외)는 TOML 주석에 둘 수 없으므로 빈칸으로 바꾼다
fn clean(c: &str) -> String {
    c.chars()
        .map(|x| if x.is_control() && x != '\t' { ' ' } else { x })
        .collect()
}

/// `이름 = 값`이면 이름(`==`는 아니다)
fn assigned_name(t: &str) -> Option<&str> {
    let end = t
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(t.len());
    let (name, rest) = t.split_at(end);
    let rest = rest.trim_start();
    (!name.is_empty() && rest.starts_with('=') && !rest.starts_with("==")).then_some(name)
}

/// 줄에서 열린 대괄호 수 - 닫힌 대괄호 수(문자열과 주석 밖만 센다)
fn bracket_depth(l: &str) -> i32 {
    let code = &l[..comment_start(l).unwrap_or(l.len())];
    let (mut depth, mut quote) = (0, None);
    let mut escaped = false;
    for ch in code.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        match (quote, ch) {
            (Some(_), '\\') => escaped = true,
            (None, '\'' | '"') => quote = Some(ch),
            (Some(q), c) if c == q => quote = None,
            (None, '[') => depth += 1,
            (None, ']') => depth -= 1,
            _ => {}
        }
    }
    depth
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_ruby_trailing_comments() {
        assert_eq!(
            trailing_comment("N = 3 # workers").as_deref(),
            Some("# workers")
        );
        assert_eq!(
            trailing_comment(r#"vb.name = "w#{i}-k8s" # x"#).as_deref(),
            Some("# x")
        );
        assert_eq!(trailing_comment(r##"a = "#{b["#"]}""##), None);
        assert_eq!(trailing_comment("s = '#not' "), None);
        assert_eq!(assigned_name("k8s_V = '1'"), Some("k8s_V"));
        assert_eq!(assigned_name("if i == 4"), None);
        assert_eq!(bracket_depth(r#"cl_val = [["a", 1], # [x"#), 1);
        // 한글 주석 뒤에 공백이 있어도 바이트 위치를 잘못 자르지 않는다
        assert_eq!(bracket_depth("N = 3  # 워커 노드 수   "), 0);
        assert_eq!(
            trailing_comment("N = 3  # 워커 노드 수   ").as_deref(),
            Some("# 워커 노드 수")
        );
        assert_eq!(bracket_depth("ctrd_V = '1.6'   # [containerd]   "), 0);
        assert_eq!(bracket_depth(r#"a = ["x\"[", "y"]"#), 0);
        assert_eq!(
            trailing_comment("x = 1 # a\u{7}b").as_deref(),
            Some("# a b")
        );
    }
}
