//! `up`의 진행 화면. 설계는 `docs/up.md`의 "진행 화면"에 있다.
//!
//! 터미널이면 끝난 단계를 1줄씩 남기고 맨 아래에 지금 단계와 그 출력의 마지막 3줄, 남은 단계, 전체 진행률을 다시 그린다.
//! 터미널이 아니면(로그 파일, 자동화 스크립트) 모든 출력을 줄로 남기고 30초 동안 출력이 없으면 실행 중이라고 알린다. 두 경우
//! 모두 전체 출력을 `.k8slab/logs/`에 남긴다.

use serde_json::{Map, Value};
use std::collections::{BTreeMap, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// `up`이 할 일 1개
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    /// 노드 이름. 모든 노드가 함께 사용하는 일(box 준비)이면 비어 있다
    pub node: String,
    /// 화면에 보일 이름
    pub label: String,
    /// 걸린 시간을 기억할 때 사용하는 이름. 같은 일이면 노드 순번과 버전이 달라도 같다([`key`])
    pub key: String,
    /// 보통 걸리는 시간. 이 PC에서 걸린 시간이 있으면 그것을 먼저 사용한다
    pub expect: Option<Duration>,
}

/// 걸린 시간을 기억할 이름. 노드 이름에서 순번과 버전 숫자를 빼므로 w1, w2가 같은 기록을 사용하고 버전이 바뀌어도 이어진다
pub fn key(node: &str, what: &str) -> String {
    let node: Vec<String> = node
        .split('-')
        .map(|p| match p {
            "k8s" => p.to_string(),
            _ => p.chars().filter(|c| !c.is_ascii_digit()).collect(),
        })
        .collect();
    format!("{}/{what}", node.join("-"))
}

/// 진행 상황을 보여 주는 곳. 시험에서는 가짜로 바꾼다
pub trait Ui {
    /// 할 일을 모두 알린다. `lab`의 `.k8slab/logs/`에 로그 파일을 만든다
    fn plan(&self, lab: &Path, title: &str, steps: Vec<Step>);
    fn start(&self, step: usize);
    /// 지금 단계의 세부 사항 1줄. 화면에서는 단계가 끝나면 접힌다
    fn info(&self, text: &str);
    /// 지금 단계의 진행 상황(box 받기 등). 화면에서는 같은 자리에 다시 그린다
    fn detail(&self, text: &str);
    /// 스크립트 출력 1줄. `k8slab: `로 시작하는 줄은 끝의 요약에 보여 준다
    fn output(&self, line: &str);
    /// 접지 않고 계속 남길 알림
    fn note(&self, text: &str);
    fn done(&self, step: usize);
    /// 지금 단계가 실패했다. 그 단계 출력의 마지막 부분과 로그 파일 위치를 보여 준다
    fn fail(&self);
    /// 모두 끝났다. "끝났습니다(걸린 시간). `what`"과 남긴 줄, `lines`를 보여 준다
    fn finish(&self, what: &str, lines: &[String]);
    /// 같은 자리에 다시 그리는 화면인지. 아니면 `detail`은 10%마다 부르는 것이 좋다
    fn live(&self) -> bool;
}

/// 스크립트가 이 글자로 시작하는 줄을 출력하면 끝의 요약에 보여 준다(노드마다 같은 줄이면 1번만)
pub const KEEP: &str = "k8slab: ";
/// 실패하면 보여 줄 줄 수
const FAIL_TAIL: usize = 40;
/// 지금 단계 아래에 보여 줄 출력 줄 수
const LIVE_TAIL: usize = 3;
/// 이만큼 출력이 없으면 실행 중이라고 알린다
const QUIET: Duration = Duration::from_secs(30);
/// 남겨 둘 로그 파일 수
const KEEP_LOGS: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Status {
    Pending,
    Running(Duration),
    Done(Duration),
    Failed(Duration),
}

/// 시작한 뒤 지난 시간을 돌려준다
type Clock = Box<dyn Fn() -> Duration + Send>;

/// 사용자가 창을 위로 올렸는지 알 수 있는 콘솔(Windows 기본 콘솔). 기본 콘솔은 커서가 보이는 창 밖에 있으면 커서를 창 아래
/// 끝으로 끌어온 뒤 상대 이동(`ESC [ n A`)을 한다. 그래서 위로 올린 채 다시 그리면 위의 줄을 덮어쓴다. 또 출력할 때마다 창을
/// 가장 아래로 되돌린다. 커서 아래에 빈 줄이 있으면(앞에서 다시 그리는 줄이 더 많았다) 창을 조금 올려도 커서가 창 안에 남으므로
/// 커서만 보고는 올렸는지 알 수 없다
trait Console: Send {
    /// 보이는 창과 커서. 알 수 없으면 없다
    fn view(&self) -> Option<View>;
    /// 커서가 창 아래 끝에 오도록 창을 옮긴다
    fn reveal(&self);
}

/// 보이는 창의 위 끝 행, 줄 수, 커서 행(버퍼 기준)
#[derive(Debug, Clone, Copy, PartialEq)]
struct View {
    top: i32,
    height: i32,
    cursor: i32,
}

/// 화면의 상태. 출력은 [`Progress`]가 잠그고 부르는 쪽과 1초에 2번 다시 그리는 스레드가 함께 사용한다
struct Board {
    out: Box<dyn Write + Send>,
    clock: Clock,
    /// 화면의 (줄 수, 칸 수). 없으면 줄로 남긴다
    size: Option<Box<dyn Fn() -> (usize, usize) + Send>>,
    /// ✓ 같은 기호를 사용할 수 있는지(Windows 10의 기본 콘솔 글꼴에는 없다)
    unicode: bool,
    /// 창을 위로 올렸는지 알 수 있는 콘솔. 없으면 늘 보인다고 본다
    console: Option<Box<dyn Console>>,
    /// 마지막으로 출력한 직후의 창. 그 뒤 창이 움직였으면 사용자가 움직인 것이다
    seen: Option<View>,
    /// 이 PC에서 걸린 시간을 적어 두는 파일
    history_path: Option<PathBuf>,
    history: BTreeMap<String, f64>,
    log: Option<std::fs::File>,
    /// 로그 파일을 열기 전(`plan` 전)에 나온 줄. 열 때 먼저 적는다
    early_log: Vec<String>,
    /// 화면에 보일 로그 파일 위치(실습 폴더 기준)
    log_path: Option<PathBuf>,
    steps: Vec<(Step, Status)>,
    began: Option<Duration>,
    /// 지금 단계의 출력(마지막 [`FAIL_TAIL`]줄)
    tail: VecDeque<String>,
    detail: Option<String>,
    last_output: Duration,
    kept: Vec<String>,
    /// 화면 맨 아래에 그려 둔 줄 수
    drawn: usize,
    drew_at: Option<Duration>,
    spin: usize,
    /// 진행률이 뒤로 가지 않게 한다
    percent: u32,
}

impl Board {
    fn new(out: Box<dyn Write + Send>, clock: Clock) -> Self {
        Board {
            out,
            clock,
            size: None,
            unicode: true,
            console: None,
            seen: None,
            history_path: None,
            history: BTreeMap::new(),
            log: None,
            early_log: Vec::new(),
            log_path: None,
            steps: Vec::new(),
            began: None,
            tail: VecDeque::new(),
            detail: None,
            last_output: Duration::ZERO,
            kept: Vec::new(),
            drawn: 0,
            drew_at: None,
            spin: 0,
            percent: 0,
        }
    }

    fn now(&self) -> Duration {
        (self.clock)()
    }

    fn current(&self) -> Option<usize> {
        self.steps
            .iter()
            .position(|(_, s)| matches!(s, Status::Running(_)))
    }

    /// 로그 파일에 적는다. 줄마다 `up`을 시작한 뒤 지난 시간(`[분:초]`)을 붙여 단계 안에서 무엇이 오래 걸리는지 볼 수 있게 한다
    fn log(&mut self, line: &str) {
        let t = self
            .began
            .map(|b| self.now().saturating_sub(b))
            .unwrap_or_default()
            .as_secs();
        let line = format!("[{:02}:{:02}] {line}", t / 60, t % 60);
        match &mut self.log {
            Some(f) => {
                let _ = writeln!(f, "{line}");
            }
            None => self.early_log.push(line),
        }
    }

    /// 계속 남는 줄. 다시 그리는 부분을 지우고 그 위에 적는다
    fn write(&mut self, line: &str) {
        self.erase();
        let _ = writeln!(self.out, "{line}");
        let _ = self.out.flush();
        self.remember_view();
    }

    fn erase(&mut self) {
        if self.drawn > 0 {
            // 다시 그리는 줄이 창 밖에 있을 때 지우면 엉뚱한 줄을 지우므로 창을 먼저 되돌린다
            if let Some(c) = &self.console {
                if c.view().is_some_and(|v| outside(v, self.drawn)) {
                    c.reveal();
                }
            }
            let _ = write!(self.out, "\x1b[{}A\x1b[J", self.drawn);
            self.drawn = 0;
        }
    }

    /// 마지막으로 출력한 뒤 사용자가 창을 위아래로 움직였는지. 창 크기가 바뀐 것은 움직인 것으로 보지 않는다
    fn scrolled(&self) -> bool {
        let Some(now) = self.console.as_ref().and_then(|c| c.view()) else {
            return false;
        };
        outside(now, self.drawn)
            || self
                .seen
                .is_some_and(|s| s.height == now.height && s.top != now.top)
    }

    fn remember_view(&mut self) {
        self.seen = self.console.as_ref().and_then(|c| c.view());
    }

    fn plan(&mut self, lab: &Path, title: &str, steps: Vec<Step>) {
        self.open_log(lab);
        self.load_history();
        self.steps = steps
            .into_iter()
            .map(|mut s| {
                if let Some(secs) = self.history.get(&s.key) {
                    s.expect = Some(Duration::from_secs_f64(*secs));
                }
                (s, Status::Pending)
            })
            .collect();
        let now = self.now();
        self.began = Some(now);
        self.last_output = now;
        let title = format!("k8slab up: {title}");
        self.log(&title);
        if self.size.is_some() {
            self.write(&format!("{title}\n"));
            self.draw();
        }
    }

    fn start(&mut self, i: usize) {
        let now = self.now();
        let Some((step, status)) = self.steps.get_mut(i) else {
            return;
        };
        *status = Status::Running(now);
        let line = format!("==> {}{}", prefix(&step.node), step.label);
        self.tail.clear();
        self.detail = None;
        self.last_output = now;
        self.log(&line);
        if self.size.is_some() {
            self.draw();
        } else {
            self.write(&line);
        }
    }

    fn info(&mut self, text: &str) {
        let node = self.node();
        let line = format!("==> {}{text}", prefix(&node));
        self.log(&line);
        if self.size.is_some() && self.current().is_some() {
            self.push_tail(text);
            self.draw_soon();
        } else {
            self.write(&line);
        }
    }

    fn detail(&mut self, text: &str) {
        self.last_output = self.now();
        if self.size.is_some() {
            self.detail = Some(text.to_string());
            self.draw_soon();
        } else {
            let line = format!("    {text}");
            self.log(&line);
            self.write(&line);
        }
    }

    fn output(&mut self, line: &str) {
        self.last_output = self.now();
        let node = self.node();
        self.log(&format!("    {node}: {line}"));
        let keep = line.strip_prefix(KEEP).map(str::trim_end);
        if let Some(k) = keep {
            if !self.kept.iter().any(|x| x == k) {
                self.kept.push(k.to_string());
            }
        }
        if self.size.is_none() {
            self.write(&format!("    {node}: {line}"));
            return;
        }
        self.detail = None;
        self.push_tail(keep.unwrap_or(line));
        self.draw_soon();
    }

    fn note(&mut self, text: &str) {
        self.log(text);
        self.write(text);
        if self.size.is_some() && self.current().is_some() {
            self.draw();
        }
    }

    fn done(&mut self, i: usize) {
        let now = self.now();
        let Some((step, status)) = self.steps.get_mut(i) else {
            return;
        };
        let Status::Running(at) = *status else { return };
        let took = now.saturating_sub(at);
        *status = Status::Done(took);
        let step = step.clone();
        self.history.insert(step.key.clone(), took.as_secs_f64());
        self.save_history();
        self.tail.clear();
        self.detail = None;
        self.log(&format!(
            "==> {}{} done ({})",
            prefix(&step.node),
            step.label,
            human(took)
        ));
        if self.size.is_some() {
            let mark = if self.unicode { "✓" } else { "+" };
            let line = self.step_line(mark, &step, &human(took));
            self.write(&line);
            self.draw();
        } else {
            self.write(&format!(
                "==> {}{} done ({})",
                prefix(&step.node),
                step.label,
                human(took)
            ));
        }
    }

    fn fail(&mut self) {
        let now = self.now();
        if let Some(i) = self.current() {
            let (step, status) = &mut self.steps[i];
            let Status::Running(at) = *status else { return };
            let took = now.saturating_sub(at);
            *status = Status::Failed(took);
            let step = step.clone();
            let failed = format!("{} failed ({})", step.label, human(took));
            self.log(&format!("==> {}{failed}", prefix(&step.node)));
            if self.size.is_some() {
                let mark = if self.unicode { "✗" } else { "x" };
                let line = self.step_line(mark, &step, &format!("failed after {}", human(took)));
                self.write(&line);
                for l in std::mem::take(&mut self.tail) {
                    self.write(&format!("     {l}"));
                }
            } else {
                self.write(&format!("==> {}{failed}", prefix(&step.node)));
            }
        }
        self.erase();
        self.steps.clear();
        self.show_log_path();
    }

    fn finish(&mut self, what: &str, lines: &[String]) {
        self.erase();
        let took = self
            .began
            .map(|b| format!(" in {}", human(self.now().saturating_sub(b))))
            .unwrap_or_default();
        self.steps.clear();
        let mut all = vec![format!("Done{took} ({what})")];
        all.append(&mut self.kept);
        all.extend(lines.iter().cloned());
        self.log(&all.join("\n"));
        if self.size.is_some() {
            self.write("");
        }
        for l in all {
            self.write(&l);
        }
        self.show_log_path();
    }

    fn show_log_path(&mut self) {
        if let Some(p) = self.log_path.take() {
            self.write(&format!("Full output: {}", p.display()));
        }
    }

    /// 스레드가 1초에 2번 부른다
    fn tick(&mut self) {
        let Some(i) = self.current() else { return };
        self.spin += 1;
        if self.size.is_some() {
            self.draw();
            return;
        }
        let now = self.now();
        if now.saturating_sub(self.last_output) >= QUIET {
            self.last_output = now;
            let (step, status) = &self.steps[i];
            let Status::Running(at) = *status else { return };
            let line = format!(
                "    {}Still running after {} (no output)",
                if step.node.is_empty() {
                    String::new()
                } else {
                    format!("{}: ", step.node)
                },
                human(now.saturating_sub(at))
            );
            self.write(&line);
        }
    }

    fn node(&self) -> String {
        self.current()
            .map(|i| self.steps[i].0.node.clone())
            .unwrap_or_default()
    }

    fn push_tail(&mut self, line: &str) {
        let line = clean(line);
        if line.trim().is_empty() {
            return;
        }
        if self.tail.len() == FAIL_TAIL {
            self.tail.pop_front();
        }
        self.tail.push_back(line);
    }

    /// 출력이 몰려올 때는 0.1초에 1번만 다시 그린다. 나머지는 [`tick`](Self::tick)이 그린다
    fn draw_soon(&mut self) {
        let now = self.now();
        if self
            .drew_at
            .is_none_or(|t| now.saturating_sub(t) >= Duration::from_millis(100))
        {
            self.draw();
        }
    }

    fn draw(&mut self) {
        // 사용자가 창을 올려 읽는 동안은 다시 그리지 않는다(기본 콘솔은 출력하면 창을 되돌린다). 남길 줄이 생기면 적는다
        if self.drawn > 0 && self.scrolled() {
            return;
        }
        let lines = self.live_lines();
        self.erase();
        let mut s = String::new();
        for l in &lines {
            s.push_str(l);
            s.push('\n');
        }
        let _ = write!(self.out, "{s}");
        let _ = self.out.flush();
        self.drawn = lines.len();
        self.drew_at = Some(self.now());
        self.remember_view();
    }

    /// 노드 이름 칸과 단계 이름 칸을 맞춘 1줄
    fn step_line(&self, mark: &str, step: &Step, time: &str) -> String {
        let nodes = self.width(|s| &s.node);
        let labels = self.width(|s| &s.label);
        let node = if nodes == 0 {
            String::new()
        } else {
            format!("{}  ", pad(&step.node, nodes))
        };
        format!(" {mark} {node}{}  {time}", pad(&step.label, labels))
    }

    fn width(&self, f: impl Fn(&Step) -> &str) -> usize {
        self.steps
            .iter()
            .map(|(s, _)| display_width(f(s)))
            .max()
            .unwrap_or(0)
            .min(44)
    }

    /// 화면 맨 아래에 다시 그리는 줄
    fn live_lines(&mut self) -> Vec<String> {
        let Some(size) = &self.size else {
            return Vec::new();
        };
        let (rows, cols) = size();
        let cols = cols.max(20) - 1;
        let now = self.now();
        let cur = self.current();
        let mut l = Vec::new();
        if let Some(i) = cur {
            let (step, status) = &self.steps[i];
            let Status::Running(at) = *status else {
                return l;
            };
            let mut time = clock(now.saturating_sub(at));
            if let Some(u) = step.expect.and_then(usually) {
                time += &format!(" / {u}");
            }
            let quiet = now.saturating_sub(self.last_output);
            if quiet >= QUIET {
                time += &format!("  (last output {} ago)", clock(quiet));
            }
            let spin = ["|", "/", "-", "\\"][self.spin % 4];
            l.push(fit(&self.step_line(spin, step, &time), cols));
            let window: Vec<String> = match &self.detail {
                Some(d) => vec![d.clone()],
                None => self
                    .tail
                    .iter()
                    .skip(self.tail.len().saturating_sub(LIVE_TAIL))
                    .cloned()
                    .collect(),
            };
            l.extend(window.iter().map(|t| fit(&format!("     {t}"), cols)));
        }
        // 남은 일: 지금 노드는 단계마다, 다음 노드부터는 노드마다 1줄. 화면이 작으면 줄인다
        let room = rows.saturating_sub(l.len() + 4);
        let dot = if self.unicode { "·" } else { "." };
        let mut pending: Vec<String> = Vec::new();
        let here = cur.map(|i| self.steps[i].0.node.clone());
        let mut k = cur.map(|i| i + 1).unwrap_or(0);
        while k < self.steps.len() {
            let (step, _) = &self.steps[k];
            if Some(&step.node) == here.as_ref() || here.is_none() {
                let time = step.expect.and_then(usually).unwrap_or_default();
                pending.push(self.step_line(dot, step, &time));
                k += 1;
                continue;
            }
            let end = self.steps[k..]
                .iter()
                .position(|(s, _)| s.node != step.node)
                .map(|n| k + n)
                .unwrap_or(self.steps.len());
            let rest = &self.steps[k..end];
            let time = rest
                .iter()
                .map(|(s, _)| s.expect)
                .sum::<Option<Duration>>()
                .and_then(usually)
                .unwrap_or_default();
            let group = Step {
                label: format!("Waiting ({})", count(rest.len(), "step", "steps")),
                ..step.clone()
            };
            pending.push(self.step_line(dot, &group, &time));
            k = end;
        }
        if pending.len() > room {
            let more = pending.len() - room.saturating_sub(1);
            pending.truncate(room.saturating_sub(1));
            pending.push(format!(" {dot} {}", count(more, "more line", "more lines")));
        }
        l.extend(
            pending
                .iter()
                .map(|t| format!("\x1b[2m{}\x1b[0m", fit(t, cols))),
        );
        l.push(String::new());
        l.push(fit(&self.bar(now), cols));
        l
    }

    /// 전체 진행률과 남은 시간. 보통 걸리는 시간을 모르는 단계가 남아 있으면 지난 시간과 단계 수만 보여 준다
    fn bar(&mut self, now: Duration) -> String {
        let began = self.began.unwrap_or(now);
        let passed = now.saturating_sub(began);
        let finished = self
            .steps
            .iter()
            .filter(|(_, s)| matches!(s, Status::Done(_)))
            .count();
        let Some(left) = self.remaining(now) else {
            let total = self.steps.len();
            return format!(
                " {} elapsed, {finished}/{total} {}",
                clock(passed),
                if total == 1 { "step" } else { "steps" }
            );
        };
        let all = (passed + left).as_secs_f64().max(1.0);
        let p = ((passed.as_secs_f64() / all * 100.0) as u32).min(99);
        self.percent = self.percent.max(p);
        let full = (self.percent as usize) / 5;
        format!(
            " [{}{}] {:>2}%   {} elapsed, {} left",
            "#".repeat(full),
            "-".repeat(20 - full),
            self.percent,
            clock(passed),
            about(left)
        )
    }

    /// 남은 시간. 끝난 단계가 보통보다 오래 걸렸으면(느린 PC) 남은 단계도 그만큼 늘려 본다
    fn remaining(&self, now: Duration) -> Option<Duration> {
        let mut usual = 0.0;
        let mut actual = 0.0;
        for (s, st) in &self.steps {
            if let (Some(e), Status::Done(t)) = (s.expect, st) {
                usual += e.as_secs_f64();
                actual += t.as_secs_f64();
            }
        }
        let ratio = if usual >= 30.0 {
            (actual / usual).clamp(0.4, 5.0)
        } else {
            1.0
        };
        let mut left = 0.0;
        for (s, st) in &self.steps {
            match st {
                Status::Pending => left += s.expect?.as_secs_f64() * ratio,
                Status::Running(at) => {
                    let e = s.expect?.as_secs_f64() * ratio;
                    left += (e - now.saturating_sub(*at).as_secs_f64()).max(e * 0.05);
                }
                _ => {}
            }
        }
        Some(Duration::from_secs_f64(left))
    }

    fn load_history(&mut self) {
        let Some(p) = &self.history_path else { return };
        let Ok(text) = std::fs::read_to_string(p) else {
            return;
        };
        if let Ok(Value::Object(m)) = serde_json::from_str::<Value>(&text) {
            self.history = m
                .into_iter()
                .filter_map(|(k, v)| v.as_f64().filter(|s| *s >= 0.0).map(|s| (k, s)))
                .collect();
        }
    }

    /// 실패해도 넘어간다(화면을 위한 기록이라 실습에는 필요 없다)
    fn save_history(&self) {
        let Some(p) = &self.history_path else { return };
        let m: Map<String, Value> = self
            .history
            .iter()
            .map(|(k, v)| (k.clone(), Value::from((v * 10.0).round() / 10.0)))
            .collect();
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(t) = serde_json::to_string_pretty(&Value::Object(m)) {
            let _ = std::fs::write(p, t + "\n");
        }
    }

    /// `.k8slab/logs/up-<시각>.log`를 만들고 오래된 로그를 지운다. 실패하면 로그 없이 진행한다
    fn open_log(&mut self, lab: &Path) {
        let dir = match crate::state::ensure_dir(lab) {
            Ok(d) => d.join("logs"),
            Err(_) => return,
        };
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        let path = dir.join(format!("up-{}.log", local_stamp()));
        if let Ok(mut f) = std::fs::File::create(&path) {
            for line in self.early_log.drain(..) {
                let _ = writeln!(f, "{line}");
            }
            self.log = Some(f);
            self.log_path = Some(
                path.strip_prefix(lab)
                    .map(Path::to_path_buf)
                    .unwrap_or(path),
            );
        }
        let mut logs: Vec<PathBuf> = std::fs::read_dir(&dir)
            .map(|d| {
                d.filter_map(|e| e.ok().map(|e| e.path()))
                    .filter(|p| {
                        p.file_name()
                            .and_then(|n| n.to_str())
                            .is_some_and(|n| n.starts_with("up-") && n.ends_with(".log"))
                    })
                    .collect()
            })
            .unwrap_or_default();
        logs.sort();
        for old in logs.iter().take(logs.len().saturating_sub(KEEP_LOGS)) {
            let _ = std::fs::remove_file(old);
        }
    }
}

/// 실제 화면. 1초에 2번 다시 그리는 스레드가 있다
pub struct Progress {
    board: Arc<Mutex<Board>>,
    stop: Arc<AtomicBool>,
    /// 할 일이 정해지면([`Ui::plan`]) 시작한다. `ssh -c`처럼 화면이 없는 명령에는 필요 없다
    ticker: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl Progress {
    /// 표준 출력에 보여 준다. 터미널이 아니거나 `K8SLAB_PROGRESS=plain`이면 줄로 남긴다
    pub fn stdout(history: Option<PathBuf>) -> Self {
        use std::io::IsTerminal;
        let plain = std::env::var("K8SLAB_PROGRESS").is_ok_and(|v| v == "plain")
            || std::env::var("TERM").is_ok_and(|v| v == "dumb");
        let live = !plain && std::io::stdout().is_terminal() && enable_ansi();
        let start = std::time::Instant::now();
        let mut board = Board::new(
            Box::new(std::io::stdout()),
            Box::new(move || start.elapsed()),
        );
        if live {
            board.size = Some(Box::new(|| {
                terminal_size::terminal_size()
                    .map(|(w, h)| (h.0 as usize, w.0 as usize))
                    .unwrap_or((24, 80))
            }));
            board.console = console();
        }
        // Windows Terminal과 VS Code 터미널에는 기호 글꼴이 있다. Windows 10의 기본 콘솔에는 없을 수 있다
        board.unicode = !cfg!(windows)
            || std::env::var_os("WT_SESSION").is_some()
            || std::env::var_os("TERM_PROGRAM").is_some();
        board.history_path = history;
        Progress {
            board: Arc::new(Mutex::new(board)),
            stop: Arc::new(AtomicBool::new(false)),
            ticker: Mutex::new(None),
        }
    }

    fn start_ticker(&self) {
        let mut t = self.ticker.lock().unwrap_or_else(|e| e.into_inner());
        if t.is_some() {
            return;
        }
        let (b, s) = (self.board.clone(), self.stop.clone());
        *t = Some(std::thread::spawn(move || {
            while !s.load(Ordering::Relaxed) {
                std::thread::park_timeout(Duration::from_millis(500));
                if !s.load(Ordering::Relaxed) {
                    lock(&b).tick();
                }
            }
        }));
    }
}

fn lock(b: &Mutex<Board>) -> MutexGuard<'_, Board> {
    b.lock().unwrap_or_else(|e| e.into_inner())
}

impl Drop for Progress {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let t = self
            .ticker
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(t) = t {
            t.thread().unpark();
            let _ = t.join();
        }
    }
}

impl Ui for Progress {
    fn plan(&self, lab: &Path, title: &str, steps: Vec<Step>) {
        lock(&self.board).plan(lab, title, steps);
        self.start_ticker();
    }
    fn start(&self, step: usize) {
        lock(&self.board).start(step)
    }
    fn info(&self, text: &str) {
        lock(&self.board).info(text)
    }
    fn detail(&self, text: &str) {
        lock(&self.board).detail(text)
    }
    fn output(&self, line: &str) {
        lock(&self.board).output(line)
    }
    fn note(&self, text: &str) {
        lock(&self.board).note(text)
    }
    fn done(&self, step: usize) {
        lock(&self.board).done(step)
    }
    fn fail(&self) {
        lock(&self.board).fail()
    }
    fn finish(&self, headline: &str, lines: &[String]) {
        lock(&self.board).finish(headline, lines)
    }
    fn live(&self) -> bool {
        lock(&self.board).size.is_some()
    }
}

fn prefix(node: &str) -> String {
    if node.is_empty() {
        String::new()
    } else {
        format!("{node}: ")
    }
}

/// 화면에 보일 줄로 다듬는다. 되돌아가는 줄(`\r`)은 마지막 것만 남기고 색 같은 제어 문자를 뺀다
fn clean(line: &str) -> String {
    let line = line.trim_end_matches('\r');
    let line = line.rsplit('\r').next().unwrap_or(line);
    let mut s = String::new();
    let mut it = line.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\x1b' {
            // CSI(ESC [ ... 글자)와 그 밖의 ESC 1글자
            if it.peek() == Some(&'[') {
                it.next();
                for d in it.by_ref() {
                    if d.is_ascii_alphabetic() {
                        break;
                    }
                }
            } else {
                it.next();
            }
        } else if c == '\t' {
            s.push(' ');
        } else if !c.is_control() {
            s.push(c);
        }
    }
    s
}

/// 터미널에서 차지하는 칸 수. 한글과 한자, 전각 문자는 2칸이다
pub fn display_width(s: &str) -> usize {
    s.chars()
        .map(|c| match c as u32 {
            0x1100..=0x115F
            | 0x2E80..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6 => 2,
            _ => 1,
        })
        .sum()
}

/// 오른쪽을 공백으로 채워 `width`칸으로 맞춘다
pub fn pad(s: &str, width: usize) -> String {
    format!("{s}{}", " ".repeat(width.saturating_sub(display_width(s))))
}

/// `width`칸 안으로 자른다. 줄이 넘어가면 다시 그릴 때 지울 줄 수가 맞지 않는다
fn fit(s: &str, width: usize) -> String {
    if display_width(s) <= width {
        return s.to_string();
    }
    let mut out = String::new();
    let mut w = 0;
    for c in s.chars() {
        let n = display_width(c.encode_utf8(&mut [0; 4]));
        if w + n > width.saturating_sub(2) {
            break;
        }
        w += n;
        out.push(c);
    }
    out + ".."
}

/// `51s`, `1m 31s`, `1h 2m`
pub fn human(d: Duration) -> String {
    let s = d.as_secs();
    match (s / 3600, s / 60 % 60, s % 60) {
        (0, 0, s) => format!("{s}s"),
        (0, m, 0) => format!("{m}m"),
        (0, m, s) => format!("{m}m {s}s"),
        (h, 0, _) => format!("{h}h"),
        (h, m, _) => format!("{h}h {m}m"),
    }
}

/// `1 step`, `2 steps`
fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// `0:52`, `1:02:03`
fn clock(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// 보통 걸리는 시간은 10초 단위로 보여 준다(정확한 값처럼 보이지 않게)
/// 보통 걸리는 시간. 1초가 안 되면 보여 주지 않는다(`usually 0s`는 어림이 고장 난 것처럼 보인다)
fn usually(d: Duration) -> Option<String> {
    (d >= Duration::from_secs(1)).then(|| format!("usually {}", human(round(d))))
}

fn round(d: Duration) -> Duration {
    let s = d.as_secs();
    if s < 15 {
        d
    } else {
        Duration::from_secs((s + 5) / 10 * 10)
    }
}

fn about(d: Duration) -> String {
    let m = d.as_secs().div_ceil(60);
    match m {
        0 | 1 => "less than 1m".into(),
        m if m >= 60 => format!("about {}", human(Duration::from_secs(m * 60))),
        m => format!("about {m}m"),
    }
}

/// 로그 파일 이름에 사용할 지금 시각(`20261213-153012`)
fn local_stamp() -> String {
    chrono::Local::now().format("%Y%m%d-%H%M%S").to_string()
}

/// Windows 콘솔이 화면을 다시 그리는 제어 문자를 받게 한다. 받지 못하면(오래된 콘솔) 줄로 남긴다
#[cfg(windows)]
fn enable_ansi() -> bool {
    use windows_sys::Win32::System::Console::{
        GetConsoleMode, GetStdHandle, SetConsoleMode, ENABLE_VIRTUAL_TERMINAL_PROCESSING,
        STD_OUTPUT_HANDLE,
    };
    unsafe {
        let h = GetStdHandle(STD_OUTPUT_HANDLE);
        let mut mode = 0;
        GetConsoleMode(h, &mut mode) != 0
            && SetConsoleMode(h, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING) != 0
    }
}

#[cfg(not(windows))]
fn enable_ansi() -> bool {
    true
}

/// Windows 기본 콘솔의 빠른 편집 모드를 비활성화한 동안의 표시. 사라질 때 원래 설정으로 되돌린다(`pause_quick_edit`)
#[must_use]
pub struct QuickEditPaused(());

impl Drop for QuickEditPaused {
    fn drop(&mut self) {
        quick_edit::restore();
    }
}

/// 명령이 도는 동안 Windows 기본 콘솔(conhost)의 빠른 편집 모드를 비활성화한다. 활성화돼 있으면 창을 클릭하는 순간 선택 상태가 되어
/// 출력이 멈추고 `up`과 `halt`가 Esc를 누를 때까지 멈춘다(2026-12-20 Windows PC에서 확인). 돌려받은 값이 사라질 때와 Ctrl-C로 끝날 때
/// 되돌린다. 콘솔 설정은 프로세스가 끝나도 그 창에 남기 때문이다. 입력이 콘솔이 아니거나 이미 꺼져 있으면 아무것도 하지 않는다
pub fn pause_quick_edit() -> Option<QuickEditPaused> {
    quick_edit::pause().then(|| QuickEditPaused(()))
}

#[cfg(windows)]
mod quick_edit {
    use std::sync::atomic::{AtomicU32, Ordering};
    use windows_sys::Win32::System::Console::{
        GetConsoleMode, GetStdHandle, SetConsoleCtrlHandler, SetConsoleMode, ENABLE_EXTENDED_FLAGS,
        ENABLE_QUICK_EDIT_MODE, STD_INPUT_HANDLE,
    };

    /// 되돌릴 원래 입력 모드. 되돌릴 것이 없으면 `NONE`
    const NONE: u32 = u32::MAX;
    static SAVED: AtomicU32 = AtomicU32::new(NONE);

    pub fn pause() -> bool {
        unsafe {
            let h = GetStdHandle(STD_INPUT_HANDLE);
            let mut mode = 0;
            // 입력이 콘솔이 아니면(파이프, 파일) 실패한다
            if GetConsoleMode(h, &mut mode) == 0 || mode & ENABLE_QUICK_EDIT_MODE == 0 {
                return false;
            }
            SAVED.store(mode, Ordering::SeqCst);
            SetConsoleCtrlHandler(Some(on_ctrl), 1);
            // 빠른 편집 모드는 ENABLE_EXTENDED_FLAGS가 함께 있어야 바뀐다
            if SetConsoleMode(h, (mode | ENABLE_EXTENDED_FLAGS) & !ENABLE_QUICK_EDIT_MODE) == 0 {
                SAVED.store(NONE, Ordering::SeqCst);
                return false;
            }
            true
        }
    }

    pub fn restore() {
        let mode = SAVED.swap(NONE, Ordering::SeqCst);
        if mode != NONE {
            unsafe {
                SetConsoleMode(GetStdHandle(STD_INPUT_HANDLE), mode | ENABLE_EXTENDED_FLAGS);
            }
        }
    }

    /// Ctrl-C, Ctrl-Break, 창 닫기: 설정을 되돌리고 다음 처리기로 넘긴다. 기본 처리기가 프로세스를 끝내므로 지금처럼 바로 끝난다
    unsafe extern "system" fn on_ctrl(_: u32) -> windows_sys::core::BOOL {
        restore();
        0
    }
}

#[cfg(not(windows))]
mod quick_edit {
    pub fn pause() -> bool {
        false
    }

    pub fn restore() {}
}

/// 커서나 그 위 `lines`줄(다시 그리는 줄)이 보이는 창 밖에 있는지
fn outside(v: View, lines: usize) -> bool {
    v.cursor > v.top + v.height - 1 || v.cursor - (lines as i32) < v.top
}

/// Windows 콘솔의 커서와 보이는 창. Windows Terminal(ConPTY)은 버퍼가 창과 같은 크기라 창이 움직이지 않는다
#[cfg(windows)]
struct Conhost;

#[cfg(windows)]
impl Conhost {
    fn info() -> Option<windows_sys::Win32::System::Console::CONSOLE_SCREEN_BUFFER_INFO> {
        use windows_sys::Win32::System::Console::{
            GetConsoleScreenBufferInfo, GetStdHandle, STD_OUTPUT_HANDLE,
        };
        unsafe {
            let mut i = std::mem::zeroed();
            (GetConsoleScreenBufferInfo(GetStdHandle(STD_OUTPUT_HANDLE), &mut i) != 0).then_some(i)
        }
    }
}

#[cfg(windows)]
impl Console for Conhost {
    fn view(&self) -> Option<View> {
        let i = Self::info()?;
        let w = i.srWindow;
        Some(View {
            top: i32::from(w.Top),
            height: i32::from(w.Bottom) - i32::from(w.Top) + 1,
            cursor: i32::from(i.dwCursorPosition.Y),
        })
    }

    fn reveal(&self) {
        use windows_sys::Win32::System::Console::{
            GetStdHandle, SetConsoleWindowInfo, SMALL_RECT, STD_OUTPUT_HANDLE,
        };
        let Some(i) = Self::info() else { return };
        let w = i.srWindow;
        let height = w.Bottom - w.Top;
        let top = (i.dwCursorPosition.Y - height).max(0);
        let rect = SMALL_RECT {
            Left: w.Left,
            Top: top,
            Right: w.Right,
            Bottom: top + height,
        };
        unsafe {
            SetConsoleWindowInfo(GetStdHandle(STD_OUTPUT_HANDLE), 1, &rect);
        }
    }
}

#[cfg(windows)]
fn console() -> Option<Box<dyn Console>> {
    Some(Box::new(Conhost))
}

#[cfg(not(windows))]
fn console() -> Option<Box<dyn Console>> {
    None
}

/// 아무것도 보여 주지 않는 화면
#[cfg(test)]
pub(crate) struct Quiet;

#[cfg(test)]
impl Ui for Quiet {
    fn plan(&self, _: &Path, _: &str, _: Vec<Step>) {}
    fn start(&self, _: usize) {}
    fn info(&self, _: &str) {}
    fn detail(&self, _: &str) {}
    fn output(&self, _: &str) {}
    fn note(&self, _: &str) {}
    fn done(&self, _: usize) {}
    fn fail(&self) {}
    fn finish(&self, _: &str, _: &[String]) {}
    fn live(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

    /// 시험용 출력과 시계
    #[derive(Clone, Default)]
    struct Shared(Arc<Mutex<Vec<u8>>>);
    impl Write for Shared {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl Shared {
        fn take(&self) -> String {
            String::from_utf8(std::mem::take(&mut *self.0.lock().unwrap())).unwrap()
        }
    }

    fn step(node: &str, label: &str, expect: Option<u64>) -> Step {
        Step {
            node: node.into(),
            label: label.into(),
            key: key(node, label),
            expect: expect.map(Duration::from_secs),
        }
    }

    fn board(live: Option<(usize, usize)>) -> (Board, Shared, Arc<AtomicU64>) {
        let out = Shared::default();
        let t = Arc::new(AtomicU64::new(0));
        let c = t.clone();
        let mut b = Board::new(
            Box::new(out.clone()),
            Box::new(move || Duration::from_secs(c.load(Ordering::Relaxed))),
        );
        b.size = live.map(|s| Box::new(move || s) as Box<dyn Fn() -> (usize, usize) + Send>);
        (b, out, t)
    }

    fn lab(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("k8slab-progress-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// 흐리게 하는 제어 문자를 뺀 줄
    fn plain(l: &str) -> String {
        l.replace("\x1b[2m", "").replace("\x1b[0m", "")
    }

    /// 시험이 창을 움직이는 콘솔. 출력해도 창은 그대로다(시험이 움직인다). 되돌리면 커서가 창 아래 끝에 온다
    struct FakeConsole {
        view: Arc<Mutex<View>>,
        reveals: Arc<AtomicU64>,
    }
    impl Console for FakeConsole {
        fn view(&self) -> Option<View> {
            Some(*self.view.lock().unwrap())
        }
        fn reveal(&self) {
            let mut v = self.view.lock().unwrap();
            v.top = v.cursor - v.height + 1;
            self.reveals.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// 창 100~149행, 커서 140행(커서 아래에 빈 줄이 있다)인 화면
    fn scrollable() -> (
        Board,
        Shared,
        Arc<AtomicU64>,
        Arc<Mutex<View>>,
        Arc<AtomicU64>,
    ) {
        let d = lab("scrolled");
        let (mut b, out, t) = board(Some((24, 100)));
        let view = Arc::new(Mutex::new(View {
            top: 100,
            height: 50,
            cursor: 140,
        }));
        let reveals = Arc::new(AtomicU64::new(0));
        b.console = Some(Box::new(FakeConsole {
            view: view.clone(),
            reveals: reveals.clone(),
        }));
        b.plan(
            &d,
            "1 node",
            vec![
                step("cp-k8s", "Boot VM", Some(20)),
                step("cp-k8s", "Install", Some(40)),
            ],
        );
        b.start(0);
        out.take();
        (b, out, t, view, reveals)
    }

    #[test]
    fn waits_while_the_window_is_scrolled_up() {
        let (mut b, out, t, view, reveals) = scrollable();
        // 조금 올려 커서가 아직 창 안에 있어도 사용자가 움직였으니 시계가 가도, 출력이 와도 다시 그리지 않는다
        view.lock().unwrap().top = 95;
        t.store(5, Ordering::Relaxed);
        b.tick();
        b.output("Booting");
        assert_eq!(out.take(), "");
        // 남길 줄은 적는다. 다시 그리는 줄이 창 안에 있으니 창을 옮기지 않아도 된다
        t.store(10, Ordering::Relaxed);
        b.done(0);
        assert_eq!(reveals.load(Ordering::Relaxed), 0);
        assert!(out.take().contains("Boot VM  10s\n"));
        // 적은 뒤의 창을 기억하므로 그 뒤로는 다시 그린다
        b.start(1);
        out.take();
        t.store(11, Ordering::Relaxed);
        b.tick();
        assert!(out.take().contains("Install"));
    }

    #[test]
    fn brings_the_window_back_before_erasing_lines_outside_it() {
        let (mut b, out, t, view, reveals) = scrollable();
        // 많이 올려 커서가 창 밖에 있다
        view.lock().unwrap().top = 80;
        t.store(5, Ordering::Relaxed);
        b.tick();
        assert_eq!(out.take(), "");
        // 지우기 전에 창을 되돌린다(되돌리지 않으면 기본 콘솔이 창 안의 다른 줄을 지운다)
        t.store(10, Ordering::Relaxed);
        b.done(0);
        assert_eq!(reveals.load(Ordering::Relaxed), 1);
        assert!(out.take().contains("Boot VM  10s\n"));
    }

    #[test]
    fn keeps_drawing_when_the_window_is_resized() {
        let (mut b, out, t, view, _) = scrollable();
        {
            let mut v = view.lock().unwrap();
            v.top = 101;
            v.height = 40;
        }
        t.store(5, Ordering::Relaxed);
        b.tick();
        assert!(out.take().contains("Boot VM"));
    }

    #[test]
    fn keeps_lines_written_before_the_log_opens() {
        let d = lab("early-log");
        let (mut b, _out, _t) = board(Some((24, 100)));
        b.note("==> cp: Provisioning did not finish last time, recreating the VM");
        b.plan(
            &d,
            "1 node",
            vec![step("cp", "Create and boot VM", Some(20))],
        );
        let log = std::fs::read_to_string(d.join(b.log_path.clone().unwrap())).unwrap();
        assert!(
            log.starts_with(
                "[00:00] ==> cp: Provisioning did not finish last time, recreating the VM\n"
            ),
            "{log}"
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn hides_estimates_under_a_second() {
        let d = lab("quick");
        let (mut b, _out, _t) = board(Some((24, 100)));
        b.plan(
            &d,
            "1 node",
            vec![
                step("w1-k8s", "Install Kubernetes", Some(40)),
                step("w1-k8s", "Join the cluster", Some(0)),
            ],
        );
        b.start(0);
        let l: Vec<String> = b.live_lines().iter().map(|l| plain(l)).collect();
        assert!(l.iter().any(|x| x.ends_with("/ usually 40s")), "{l:?}");
        assert!(
            l.iter().any(|x| x.trim_end().ends_with("Join the cluster")),
            "{l:?}"
        );
        assert!(!l.iter().any(|x| x.contains("usually 0s")), "{l:?}");
    }

    #[test]
    fn shows_current_step_tail_and_what_is_left() {
        let d = lab("live");
        let (mut b, out, t) = board(Some((24, 100)));
        b.plan(
            &d,
            "2 nodes",
            vec![
                step("cp-k8s", "Create and boot VM", Some(50)),
                step("cp-k8s", "Install Kubernetes", Some(90)),
                step("w1-k8s", "Create and boot VM", Some(50)),
                step("w1-k8s", "Install Kubernetes", Some(70)),
            ],
        );
        b.start(0);
        t.store(48, Ordering::Relaxed);
        b.done(0);
        b.start(1);
        t.store(60, Ordering::Relaxed);
        for l in ["a", "b\x1b[31mred\x1b[0m", "c", "first\rd"] {
            b.output(l);
        }
        out.take();
        let l: Vec<String> = b.live_lines().iter().map(|l| plain(l)).collect();
        assert_eq!(
            l,
            [
                " | cp-k8s  Install Kubernetes  0:12 / usually 1m 30s",
                "     bred",
                "     c",
                "     d",
                " · w1-k8s  Waiting (2 steps)   usually 2m",
                "",
                " [####----------------] 24%   1:00 elapsed, about 4m left",
            ]
        );
        // 끝난 단계는 1줄로 남고 스크립트 출력은 접힌다
        t.store(130, Ordering::Relaxed);
        b.done(1);
        let shown = out.take();
        assert!(
            shown.contains(" ✓ cp-k8s  Install Kubernetes  1m 22s\n"),
            "{shown:?}"
        );
        assert!(!shown.contains("bred"), "{shown:?}");
        // 로그에는 모두 남는다
        let log = std::fs::read_to_string(d.join(b.log_path.clone().unwrap())).unwrap();
        // 줄마다 시작한 뒤 지난 시간이 붙는다
        assert!(
            log.contains("[01:00]     cp-k8s: b\x1b[31mred\x1b[0m\n"),
            "{log}"
        );
        assert!(
            log.contains("[02:10] ==> cp-k8s: Install Kubernetes done (1m 22s)\n"),
            "{log}"
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn unknown_times_show_elapsed_and_steps_only() {
        let d = lab("unknown");
        let (mut b, _, t) = board(Some((24, 80)));
        b.plan(
            &d,
            "1 node",
            vec![step("cp", "Boot VM", Some(50)), step("cp", "a.sh", None)],
        );
        b.start(0);
        t.store(75, Ordering::Relaxed);
        let l = b.live_lines();
        assert_eq!(l.last().unwrap(), " 1:15 elapsed, 0/2 steps");
        // 30초 넘게 출력이 없으면 마지막 출력이 언제였는지 보여 준다
        assert!(l[0].contains("(last output 1:15 ago)"), "{}", l[0]);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn small_screen_is_not_overflowed() {
        let d = lab("small");
        let (mut b, _, _) = board(Some((10, 40)));
        let steps = (1..=9)
            .map(|i| {
                step(
                    &format!("w{i}"),
                    "Install and configure Kubernetes and containerd",
                    Some(60),
                )
            })
            .collect();
        b.plan(&d, "9 nodes", steps);
        b.start(0);
        for i in 0..5 {
            b.output(&format!("{i} {}", "x".repeat(100)));
        }
        let l = b.live_lines();
        assert!(l.len() < 10, "{l:?}");
        assert!(l.iter().all(|l| display_width(&plain(l)) < 40), "{l:?}");
        assert!(l.iter().any(|l| l.contains(" more lines")), "{l:?}");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn failure_shows_the_tail_and_log_path() {
        let d = lab("fail");
        let (mut b, out, t) = board(Some((24, 100)));
        b.plan(&d, "1 node", vec![step("cp", "a.sh", None)]);
        b.start(0);
        for i in 0..50 {
            b.output(&format!("line {i}"));
        }
        t.store(5, Ordering::Relaxed);
        out.take();
        b.fail();
        let s = out.take();
        assert!(
            s.contains(" ✗ cp  a.sh  failed after 5s\n     line 10\n"),
            "{s:?}"
        );
        assert!(!s.contains("line 9\n"), "{s:?}");
        assert!(s.contains("line 49\n"), "{s:?}");
        assert!(s.contains("Full output: "), "{s:?}");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn plain_output_keeps_every_line_and_tells_it_is_running() {
        let d = lab("plain");
        let (mut b, out, t) = board(None);
        b.plan(&d, "1 node", vec![step("cp", "a.sh", None)]);
        b.start(0);
        b.output("hello");
        t.store(29, Ordering::Relaxed);
        b.tick();
        t.store(31, Ordering::Relaxed);
        b.tick();
        t.store(40, Ordering::Relaxed);
        b.tick();
        b.output("k8slab: Kubernetes v1.37.4");
        b.done(0);
        b.finish("1 node", &["Connect: k8slab ssh cp".into()]);
        let s = out.take();
        let want = [
            "==> cp: a.sh",
            "    cp: hello",
            "    cp: Still running after 31s (no output)",
            "    cp: k8slab: Kubernetes v1.37.4",
            "==> cp: a.sh done (40s)",
            "Done in 40s (1 node)",
            "Kubernetes v1.37.4",
            "Connect: k8slab ssh cp",
            "Full output: ",
        ];
        assert!(s.starts_with(&want.join("\n")), "{s}");
        assert!(!s.contains('\x1b'), "{s:?}");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn remembers_how_long_steps_took_on_this_pc() {
        let d = lab("history");
        let h = d.join("timings.json");
        let steps = || vec![step("w1-k8s-1.35.0", "a.sh", Some(100))];
        let (mut b, _, t) = board(None);
        b.history_path = Some(h.clone());
        b.plan(&d, "", steps());
        b.start(0);
        t.store(42, Ordering::Relaxed);
        b.done(0);
        // 다른 워커와 다른 버전도 같은 기록을 본다
        let (mut b, _, _) = board(None);
        b.history_path = Some(h);
        b.plan(&d, "", vec![step("w2-k8s-1.37.4", "a.sh", Some(100))]);
        assert_eq!(b.steps[0].0.expect, Some(Duration::from_secs(42)));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn slow_pc_makes_the_rest_longer() {
        let d = lab("ratio");
        let (mut b, _, t) = board(Some((24, 80)));
        b.plan(
            &d,
            "",
            vec![step("cp", "a", Some(60)), step("cp", "b", Some(60))],
        );
        b.start(0);
        t.store(120, Ordering::Relaxed);
        b.done(0);
        b.start(1);
        // 보통 60초가 120초 걸렸으므로 다음 60초도 120초로 본다
        assert_eq!(
            b.remaining(Duration::from_secs(120)),
            Some(Duration::from_secs(120))
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn texts() {
        assert_eq!(human(Duration::from_secs(51)), "51s");
        assert_eq!(human(Duration::from_secs(91)), "1m 31s");
        assert_eq!(human(Duration::from_secs(3720)), "1h 2m");
        assert_eq!(clock(Duration::from_secs(52)), "0:52");
        assert_eq!(clock(Duration::from_secs(3723)), "1:02:03");
        assert_eq!(about(Duration::from_secs(20)), "less than 1m");
        assert_eq!(about(Duration::from_secs(740)), "about 13m");
        assert_eq!(fit("쿠버네티스 설치", 11), "쿠버네티..");
        assert_eq!(key("w3-k8s-1.35.0", "boot"), "w-k8s-../boot");
    }
}
