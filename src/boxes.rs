//! box 찾기. `~/.k8slab/boxes/`와 베이그런트가 받아 둔 box(`$VAGRANT_HOME` 또는 `~/.vagrant.d`의 `boxes/`)를 본다.
//! 2곳 모두 베이그런트와 같은 구조(`<이름에서 /를 -VAGRANTSLASH-로>/<버전>/<아키텍처>/virtualbox/`)다.
//!
//! 캐시에 box가 있으면 카탈로그를 읽지 않는다. 버전을 지정하지 않았으면 캐시 여러 곳을 통틀어 가장 높은 버전을 사용한다
//! (베이그런트 `action/builtin/handle_box.rb`와 같다). 캐시에 없으면 카탈로그에서 선택해 받고 SHA-256을 확인한 뒤
//! `~/.k8slab/boxes/`에 푼다([`fetch`]).

use crate::progress::Ui;
use sha2::{Digest, Sha256};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// 찾은 box
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoxDir {
    /// `box.ovf`가 있는 폴더
    pub path: PathBuf,
    pub version: String,
    /// `arm64` 또는 `amd64`
    pub arch: &'static str,
    /// box의 NIC1 MAC(box에 든 Vagrantfile의 `config.vm.base_mac`)
    pub base_mac: Option<String>,
}

impl BoxDir {
    pub fn ovf(&self) -> PathBuf {
        self.path.join("box.ovf")
    }
}

/// 실행 중인 호스트의 아키텍처. 실행 파일의 빌드 대상이 아니라 실제 CPU를 본다
/// (x86_64 실행 파일을 Apple Silicon의 Rosetta로 돌려도 arm64를 선택하도록)
pub fn host_arch() -> &'static str {
    if cfg!(target_os = "macos") {
        let out = std::process::Command::new("sysctl")
            .args(["-n", "hw.optional.arm64"])
            .output();
        return match out {
            Ok(o) if String::from_utf8_lossy(&o.stdout).trim() == "1" => "arm64",
            _ => "amd64",
        };
    }
    match std::env::consts::ARCH {
        "aarch64" => "arm64",
        _ => "amd64",
    }
}

/// 사용자 홈 폴더
pub fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

/// k8slab이 사용자마다 1번만 두는 것(box, ssh 키, 단계별 시간)을 두는 곳
pub fn data_dir() -> Option<PathBuf> {
    home().map(|h| h.join(".k8slab"))
}

/// box를 찾을 곳. 같은 버전이 여러 곳에 있으면 먼저 나온 곳의 box를 사용한다
pub fn roots() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(d) = data_dir() {
        out.push(d.join("boxes"));
    }
    match std::env::var_os("VAGRANT_HOME") {
        // VirtualBox 명령은 다른 폴더에서 실행하므로(`vbox::VBoxManage`) 상대 경로는 지금 폴더 기준으로 바꿔 둔다
        Some(v) => {
            let v = PathBuf::from(v);
            out.push(std::path::absolute(&v).unwrap_or(v).join("boxes"))
        }
        None => {
            if let Some(h) = home() {
                out.push(h.join(".vagrant.d").join("boxes"));
            }
        }
    }
    out
}

/// 캐시에서 box를 찾는다. `version`이 없으면 가장 높은 버전
pub fn find_cached(
    roots: &[PathBuf],
    name: &str,
    version: Option<&str>,
    arch: &'static str,
) -> Option<BoxDir> {
    let escaped = escape(name);
    // (버전, 앞 곳일수록 큰 값, box)
    let mut found: Vec<(Vec<u64>, usize, BoxDir)> = Vec::new();
    for (rank, root) in roots.iter().enumerate() {
        let Ok(entries) = std::fs::read_dir(root.join(&escaped)) else {
            continue;
        };
        for e in entries.flatten() {
            let v = e.file_name().to_string_lossy().into_owned();
            if version.is_some_and(|want| want != v) {
                continue;
            }
            let dir = e.path().join(arch).join("virtualbox");
            if dir.join("box.ovf").is_file() {
                let base_mac = base_mac(&dir);
                found.push((
                    version_key(&v),
                    roots.len() - rank,
                    BoxDir {
                        path: dir,
                        version: v,
                        arch,
                        base_mac,
                    },
                ));
            }
        }
    }
    found.sort_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));
    found.pop().map(|(_, _, b)| b)
}

/// 캐시 폴더 이름. 베이그런트와 같게 `/`를 `-VAGRANTSLASH-`로 바꾼다
fn escape(name: &str) -> String {
    name.replace('/', "-VAGRANTSLASH-")
}

/// "1.0.0" → [1, 0, 0]. 숫자가 아닌 부분은 0으로 본다
fn version_key(v: &str) -> Vec<u64> {
    v.split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

/// box에 든 Vagrantfile의 `config.vm.base_mac = "..."`
fn base_mac(dir: &Path) -> Option<String> {
    let s = std::fs::read_to_string(dir.join("Vagrantfile")).ok()?;
    let line = s.lines().find(|l| l.contains("base_mac"))?;
    let v = line.split('"').nth(1)?;
    (v.len() == 12 && v.chars().all(|c| c.is_ascii_hexdigit())).then(|| v.to_uppercase())
}

/// box 카탈로그 기본 주소. `[lab]`에 `box_url`이 없으면 `<이 주소>/<box 이름>`을 읽는다
pub const CATALOG_BASE: &str = "https://box.kuberneteslab.dev";

/// 카탈로그에서 선택한 box 파일
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remote {
    pub version: String,
    pub url: String,
    /// 소문자 16진수
    pub sha256: String,
}

/// 카탈로그(베이그런트 box 메타데이터 JSON)에서 VirtualBox용, `arch`용 box를 선택한다. `version`이 없으면 그 아키텍처의
/// box가 있는 가장 높은 버전이다(`lib/vagrant/box_metadata.rb`). 아키텍처가 정확히 같은 것만 선택한다
pub fn choose(catalog: &str, version: Option<&str>, arch: &str) -> Result<Remote, String> {
    let v: serde_json::Value =
        serde_json::from_str(catalog).map_err(|e| format!("the box catalog is not JSON: {e}"))?;
    let versions = v
        .get("versions")
        .and_then(|x| x.as_array())
        .ok_or("the box catalog has no versions")?;
    let field =
        |x: &serde_json::Value, k: &str| x.get(k).and_then(|y| y.as_str()).map(String::from);
    // (버전, 그 버전의 VirtualBox box)
    let mut found: Vec<(String, Option<&serde_json::Value>)> = Vec::new();
    for ver in versions {
        let Some(name) = field(ver, "version") else {
            continue;
        };
        let provider = ver
            .get("providers")
            .and_then(|p| p.as_array())
            .into_iter()
            .flatten()
            .find(|p| {
                field(p, "name").as_deref() == Some("virtualbox")
                    && field(p, "architecture").as_deref() == Some(arch)
            });
        found.push((name, provider));
    }
    let all: Vec<&str> = found.iter().map(|(n, _)| n.as_str()).collect();
    let (ver, provider) = match version {
        Some(want) => {
            let (n, p) = found.iter().find(|(n, _)| n == want).ok_or_else(|| {
                format!(
                    "the box catalog has no version {want} (available: {})",
                    all.join(", ")
                )
            })?;
            let p = p.ok_or_else(|| format!("version {want} has no VirtualBox box for {arch}"))?;
            (n.clone(), p)
        }
        None => found
            .iter()
            .filter_map(|(n, p)| p.map(|p| (n, p)))
            .max_by_key(|(n, _)| version_key(n))
            .map(|(n, p)| (n.clone(), p))
            .ok_or_else(|| format!("the box catalog has no VirtualBox box for {arch}"))?,
    };
    let url =
        field(provider, "url").ok_or_else(|| format!("the box for version {ver} has no url"))?;
    match field(provider, "checksum_type").as_deref() {
        Some("sha256") => {}
        other => {
            return Err(format!(
                "the box for version {ver} has an unsupported checksum_type {other:?} (only sha256 is supported)"
            ))
        }
    }
    let sha256 = field(provider, "checksum")
        .map(|c| c.to_ascii_lowercase())
        .ok_or_else(|| format!("the box for version {ver} has no checksum"))?;
    Ok(Remote {
        version: ver,
        url,
        sha256,
    })
}

/// 오류와 그 원인을 모두 차례로 적는다. tar 오류는 연결 종료나 디스크 부족 같은 원인을 따로 갖고 있다
pub(crate) fn chain(e: &dyn std::error::Error) -> String {
    let mut s = e.to_string();
    let mut cur = e.source();
    while let Some(c) = cur {
        let t = c.to_string();
        if !s.contains(&t) {
            s += ": ";
            s += &t;
        }
        cur = c.source();
    }
    s
}

/// URL의 호스트 이름
fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    if let Some(v6) = host.strip_prefix('[') {
        return v6.split(']').next().unwrap_or("");
    }
    host.split(':').next().unwrap_or("")
}

/// 사용할 프록시. curl(베이그런트가 사용한다)과 같은 규칙이다. https는 `https_proxy`, `HTTPS_PROXY`, http는 `http_proxy`
/// (대문자는 보지 않는다), 없으면 `all_proxy`, `ALL_PROXY`. `no_proxy`, `NO_PROXY`에 맞는 호스트(같거나 그 도메인 아래,
/// `*`는 모두)는 프록시를 거치지 않는다. ureq의 기본 규칙은 `ALL_PROXY`를 먼저 보아 curl과 다르다
fn proxy_for(url: &str, env: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let get = |names: &[&str]| {
        names
            .iter()
            .find_map(|n| env(n).filter(|v| !v.trim().is_empty()))
    };
    let host = host_of(url).to_ascii_lowercase();
    if let Some(list) = get(&["no_proxy", "NO_PROXY"]) {
        let skip = list.split(',').map(str::trim).any(|e| {
            let e = e
                .trim_start_matches("*.")
                .trim_start_matches('.')
                .to_ascii_lowercase();
            e == "*" || (!e.is_empty() && (host == e || host.ends_with(&format!(".{e}"))))
        });
        if skip {
            return None;
        }
    }
    let scheme = if url.starts_with("https://") {
        get(&["https_proxy", "HTTPS_PROXY"])
    } else {
        get(&["http_proxy"])
    };
    scheme.or_else(|| get(&["all_proxy", "ALL_PROXY"]))
}

/// box와 카탈로그를 받을 때 기다리는 시간. 받는 도중 60초 동안 아무것도 오지 않으면 멈춘다
const CONNECT: Duration = Duration::from_secs(30);
const READ: Duration = Duration::from_secs(60);

/// `connect`는 접속을, `read`는 받는 도중 아무것도 오지 않는 것을 기다리는 시간이다
pub(crate) fn agent(url: &str, connect: Duration, read: Duration) -> Result<ureq::Agent, String> {
    let proxy = match proxy_for(url, &|k| std::env::var(k).ok()) {
        Some(p) => Some(
            ureq::Proxy::new(&p)
                .map_err(|e| format!("Could not read the proxy setting ({p}): {e}"))?,
        ),
        None => None,
    };
    // 인증서는 OS의 인증서 저장소로 확인한다. 회사나 학교 네트워크, 백신이 HTTPS를 검사하려고 OS에 넣어 둔 인증서도
    // 믿는다(Windows의 베이그런트도 OS 저장소를 사용한다)
    let tls = ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    Ok(ureq::Agent::config_builder()
        .timeout_connect(Some(connect))
        .timeout_per_read(Some(read))
        .user_agent(format!("k8slab/{}", env!("CARGO_PKG_VERSION")))
        .proxy(proxy)
        .tls_config(tls)
        .build()
        .new_agent())
}

/// 캐시에 없는 box를 받는다. 카탈로그는 `box_url`(없으면 [`CATALOG_BASE`]`/<box 이름>`)이다. `root`(`~/.k8slab/boxes`)에
/// 베이그런트와 같은 구조로 풀고 그 box를 돌려준다
pub fn fetch(
    root: &Path,
    name: &str,
    box_url: Option<&str>,
    version: Option<&str>,
    arch: &'static str,
    ui: &dyn Ui,
) -> Result<BoxDir, String> {
    let url = box_url
        .map(String::from)
        .unwrap_or_else(|| format!("{CATALOG_BASE}/{name}"));
    let catalog = agent(&url, CONNECT, READ)?
        .get(&url)
        .header("Accept", "application/json")
        .call()
        .and_then(|mut r| r.body_mut().read_to_string())
        .map_err(|e| format!("Could not read the box catalog ({url}): {}", chain(&e)))?;
    let remote = choose(&catalog, version, arch).map_err(|e| format!("{url}: {e}"))?;
    let dest = root
        .join(escape(name))
        .join(&remote.version)
        .join(arch)
        .join("virtualbox");
    ui.info(&format!(
        "Downloading box {name} {} ({arch})",
        remote.version
    ));
    let mut progress = Percent { ui, last: None };
    download(&remote, &dest, ui, &mut |done, total| {
        progress.show(done, total)
    })?;
    find_cached(&[root.to_path_buf()], name, Some(&remote.version), arch)
        .ok_or_else(|| format!("Could not find the downloaded box: {}", dest.display()))
}

/// 읽은 만큼 SHA-256을 계산하고 진행 상황을 알린다
struct Hashing<'a, R> {
    inner: R,
    hasher: Sha256,
    done: u64,
    total: Option<u64>,
    progress: &'a mut dyn FnMut(u64, Option<u64>),
}

impl<R: Read> Read for Hashing<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.hasher.update(&buf[..n]);
        self.done += n as u64;
        (self.progress)(self.done, self.total);
        Ok(n)
    }
}

/// box 파일을 받으면서 바로 푼다. 받은 파일을 따로 두지 않아 디스크와 시간을 아낀다. 다 받은 뒤 SHA-256이 다르면
/// 푼 것을 지운다. 풀 때는 `<dest>.part`에 풀고 마지막에 이름을 바꾸므로 도중에 멈춰도 캐시에 반쪽 box가 남지 않는다.
///
/// 같은 box를 받는 k8slab이 여럿이면 `<dest>.lock`의 파일 잠금으로 1개씩 받는다(베이그런트도 잠근다,
/// `box_add.rb`). 잠금은 프로세스가 끝나면(Ctrl-C 포함) OS가 푼다. 기다린 뒤에는 먼저 받은 box를 사용한다
fn download(
    remote: &Remote,
    dest: &Path,
    ui: &dyn Ui,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<(), String> {
    let fail =
        |e: &dyn std::fmt::Display| format!("Could not download the box ({}): {e}", remote.url);
    let parent = dest.parent().unwrap_or(dest);
    std::fs::create_dir_all(parent)
        .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
    let lock_path = dest.with_extension("lock");
    let lock = std::fs::File::create(&lock_path)
        .map_err(|e| format!("failed to create {}: {e}", lock_path.display()))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => {
            ui.info("Waiting for another k8slab to finish downloading the same box");
            lock.lock()
                .map_err(|e| format!("failed to lock {}: {e}", lock_path.display()))?;
        }
        Err(std::fs::TryLockError::Error(e)) => {
            return Err(format!("failed to lock {}: {e}", lock_path.display()))
        }
    }
    if dest.join("box.ovf").is_file() {
        return Ok(());
    }
    // box.ovf가 없는 폴더(손으로 지운 경우 등)는 지우고 다시 받는다. 그대로 두면 이름을 바꿀 수 없다
    if dest.exists() {
        std::fs::remove_dir_all(dest)
            .map_err(|e| format!("failed to delete {}: {e}", dest.display()))?;
    }
    let agent = agent(&remote.url, CONNECT, READ)?;
    let mut resp = agent
        .get(&remote.url)
        .call()
        .map_err(|e| fail(&chain(&e)))?;
    let total = resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok());
    let tmp = dest.with_extension("part");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp)
        .map_err(|e| format!("failed to create {}: {e}", tmp.display()))?;
    let result = (|| {
        let mut hashing = Hashing {
            inner: resp.body_mut().as_reader(),
            hasher: Sha256::new(),
            done: 0,
            total,
            progress,
        };
        // 첫 2바이트로 gzip인지 본다. 네트워크에서 한 번에 1바이트만 올 수도 있어 2바이트를 다 읽는다
        let mut head = [0u8; 2];
        hashing
            .read_exact(&mut head)
            .map_err(|e| fail(&format!("the box file is too short: {e}")))?;
        let gzip = head == [0x1f, 0x8b];
        let mut buf = BufReader::with_capacity(1 << 16, (&head[..]).chain(&mut hashing));
        let unpacked = if gzip {
            tar::Archive::new(flate2::bufread::GzDecoder::new(&mut buf)).unpack(&tmp)
        } else {
            tar::Archive::new(&mut buf).unpack(&tmp)
        };
        unpacked.map_err(|e| fail(&format!("failed while downloading: {}", chain(&e))))?;
        // tar 끝 뒤에 남은 바이트까지 읽어야 파일 전체의 SHA-256이 나온다
        std::io::copy(&mut buf, &mut std::io::sink()).map_err(|e| fail(&chain(&e)))?;
        drop(buf);
        let got: String = hashing
            .hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if got != remote.sha256 {
            return Err(format!(
                "The SHA-256 of the box does not match the catalog ({}): downloaded {got}, catalog {}",
                remote.url, remote.sha256
            ));
        }
        if !tmp.join("box.ovf").is_file() {
            return Err(format!(
                "The downloaded box has no box.ovf ({})",
                remote.url
            ));
        }
        Ok(())
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(e);
    }
    std::fs::rename(&tmp, dest).map_err(|e| format!("failed to rename {}: {e}", tmp.display()))
}

/// 받는 진행 상황. 다시 그리는 화면이면 1%마다, 줄로 남기면 10%마다 알린다
struct Percent<'a> {
    ui: &'a dyn Ui,
    last: Option<u64>,
}

impl Percent<'_> {
    fn show(&mut self, done: u64, total: Option<u64>) {
        let mb = |b: u64| b / 1_000_000;
        let (key, text) = match total {
            Some(t) if t > 0 => {
                let pct = done * 100 / t;
                let step = if self.ui.live() { pct } else { pct / 10 * 10 };
                (step, format!("{pct}% ({}/{} MB)", mb(done), mb(t)))
            }
            _ => (mb(done) / 50, format!("{} MB", mb(done))),
        };
        if self.last == Some(key) {
            return;
        }
        self.last = Some(key);
        self.ui.detail(&format!("Downloading: {text}"));
    }
}

/// 시험용 HTTP 서버와 box 파일
#[cfg(test)]
pub(crate) mod testserver {
    use std::io::{Read, Write};
    use std::time::Duration;

    /// 내줄 내용 1개
    #[derive(Clone, Default)]
    pub struct Route {
        pub path: String,
        pub body: Vec<u8>,
        /// 64 KiB마다 쉬는 시간(느린 네트워크)
        pub delay: Duration,
        /// Content-Length는 전체로 알리고 절반만 보낸 뒤 연결을 끊는다
        pub cut_half: bool,
        /// 요청 받은 횟수
        pub hits: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    /// `routes`를 내주는 HTTP 서버를 띄우고 주소(`http://127.0.0.1:<포트>`)를 돌려준다. `routes`는 주소를 받아 만든다
    /// (카탈로그에 box 주소를 넣기 위해). 본문의 첫 1바이트는 따로 보낸다(네트워크가 조금씩 주는 경우)
    pub fn serve(routes: impl FnOnce(&str) -> Vec<Route>) -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let routes = routes(&base);
        std::thread::spawn(move || {
            for c in l.incoming() {
                let Ok(mut c) = c else { continue };
                let routes = routes.clone();
                std::thread::spawn(move || {
                    let mut head = Vec::new();
                    let mut b = [0u8; 1024];
                    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                        match c.read(&mut b) {
                            Ok(0) | Err(_) => return,
                            Ok(n) => head.extend_from_slice(&b[..n]),
                        }
                    }
                    let head = String::from_utf8_lossy(&head);
                    let path = head.split_whitespace().nth(1).unwrap_or("").to_string();
                    let Some(r) = routes.iter().find(|r| r.path == path) else {
                        let _ = c.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                        return;
                    };
                    r.hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let _ = write!(
                        c,
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        r.body.len()
                    );
                    let body = if r.cut_half {
                        &r.body[..r.body.len() / 2]
                    } else {
                        &r.body[..]
                    };
                    let (first, rest) = body.split_at(body.len().min(1));
                    let _ = c.write_all(first);
                    let _ = c.flush();
                    std::thread::sleep(Duration::from_millis(20));
                    for chunk in rest.chunks(64 * 1024) {
                        if c.write_all(chunk).is_err() {
                            return;
                        }
                        std::thread::sleep(r.delay);
                    }
                });
            }
        });
        base
    }

    /// box.ovf, 디스크(`disk` 바이트), base_mac이 든 Vagrantfile을 담은 box 파일. 실제 box처럼 디스크를 box.ovf보다 먼저 둔다
    pub fn box_file(gzip: bool, disk: usize) -> Vec<u8> {
        let mut tar = tar::Builder::new(Vec::new());
        // 압축되지 않는 내용(실제 디스크처럼 gzip으로 거의 줄지 않는다)
        let mut x: u32 = 2463534242;
        let disk_data: Vec<u8> = (0..disk)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x as u8
            })
            .collect();
        let files: [(&str, &[u8]); 3] = [
            ("./Vagrantfile", b"config.vm.base_mac = \"080027000001\"\n"),
            ("./disk001.vmdk", &disk_data),
            ("./box.ovf", b"<ovf/>"),
        ];
        for (name, data) in files {
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mode(0o644);
            h.set_cksum();
            tar.append_data(&mut h, name, data).unwrap();
        }
        let raw = tar.into_inner().unwrap();
        if !gzip {
            return raw;
        }
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&raw).unwrap();
        gz.finish().unwrap()
    }

    pub fn sha256(data: &[u8]) -> String {
        use sha2::Digest;
        sha2::Sha256::digest(data)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// 버전 1.0.0의 amd64 box 1개가 든 카탈로그와 box 파일(`file`)을 내주는 서버. 카탈로그 주소를 돌려준다
    pub fn catalog_with(file: Route, checksum: String) -> String {
        let base = serve(|base| {
            let catalog = format!(
                r#"{{"name":"sysnet4admin/Ubuntu-k8s","versions":[{{"version":"1.0.0","providers":[
                  {{"name":"virtualbox","architecture":"amd64","checksum_type":"sha256",
                    "checksum":"{checksum}","url":"{base}/files/1.0.0-amd64.box"}}]}}]}}"#
            );
            vec![
                Route {
                    path: "/sysnet4admin/Ubuntu-k8s".into(),
                    body: catalog.into_bytes(),
                    ..Default::default()
                },
                Route {
                    path: "/files/1.0.0-amd64.box".into(),
                    ..file
                },
            ]
        });
        format!("{base}/sysnet4admin/Ubuntu-k8s")
    }

    /// 작은 box를 바로 내주는 카탈로그 서버
    pub fn catalog_server(box_data: Vec<u8>, checksum: String) -> String {
        catalog_with(
            Route {
                body: box_data,
                ..Default::default()
            },
            checksum,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::progress::Quiet;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("k8slab-boxes-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn put_box(root: &Path, version: &str, arch: &str, mac: Option<&str>) {
        let d = root
            .join("sysnet4admin-VAGRANTSLASH-Ubuntu-k8s")
            .join(version)
            .join(arch)
            .join("virtualbox");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("box.ovf"), "<ovf/>").unwrap();
        if let Some(m) = mac {
            std::fs::write(
                d.join("Vagrantfile"),
                format!(
                    "Vagrant.configure(\"2\") do |config|\n  config.vm.base_mac = \"{m}\"\nend\n"
                ),
            )
            .unwrap();
        }
    }

    #[test]
    fn picks_highest_or_pinned_version() {
        let a = temp("a");
        put_box(&a, "0.9.0", "arm64", None);
        put_box(&a, "1.0.0", "arm64", Some("08002726b90e"));
        put_box(&a, "1.10.0", "amd64", None);
        let name = "sysnet4admin/Ubuntu-k8s";
        let b = find_cached(std::slice::from_ref(&a), name, None, "arm64").unwrap();
        assert_eq!(b.version, "1.0.0");
        assert_eq!(b.base_mac.as_deref(), Some("08002726B90E"));
        assert_eq!(
            find_cached(std::slice::from_ref(&a), name, Some("0.9.0"), "arm64")
                .unwrap()
                .version,
            "0.9.0"
        );
        assert!(find_cached(std::slice::from_ref(&a), name, Some("2.0.0"), "arm64").is_none());
        assert_eq!(
            find_cached(std::slice::from_ref(&a), name, None, "amd64")
                .unwrap()
                .version,
            "1.10.0"
        );
        std::fs::remove_dir_all(&a).unwrap();
    }

    #[test]
    fn highest_version_across_roots_then_first_root() {
        let (a, b) = (temp("first"), temp("second"));
        put_box(&a, "1.0.0", "arm64", None);
        put_box(&b, "2.0.0", "arm64", None);
        put_box(&b, "1.0.0", "arm64", None);
        let roots = [a.clone(), b.clone()];
        let name = "sysnet4admin/Ubuntu-k8s";
        let got = find_cached(&roots, name, None, "arm64").unwrap();
        assert!(got.path.starts_with(&b) && got.version == "2.0.0");
        let got = find_cached(&roots, name, Some("1.0.0"), "arm64").unwrap();
        assert!(got.path.starts_with(&a));
        std::fs::remove_dir_all(&a).unwrap();
        std::fs::remove_dir_all(&b).unwrap();
    }

    const CATALOG: &str = r#"{"name":"sysnet4admin/Ubuntu-k8s","versions":[
      {"version":"0.9.0","providers":[{"name":"virtualbox","architecture":"arm64","checksum_type":"sha256","checksum":"AA","url":"u-0.9-arm"}]},
      {"version":"1.0.0","providers":[
        {"name":"virtualbox","architecture":"arm64","checksum_type":"sha256","checksum":"BB","url":"u-1.0-arm"},
        {"name":"virtualbox","architecture":"amd64","checksum_type":"sha256","checksum":"CC","url":"u-1.0-amd"}]},
      {"version":"1.2.0","providers":[{"name":"virtualbox","architecture":"amd64","checksum_type":"sha256","checksum":"DD","url":"u-1.2-amd"}]},
      {"version":"1.3.0","providers":[{"name":"vmware_desktop","architecture":"arm64","checksum_type":"sha256","checksum":"EE","url":"u-1.3-vmw"}]}
    ]}"#;

    #[test]
    fn chooses_highest_version_for_the_arch() {
        let r = choose(CATALOG, None, "arm64").unwrap();
        assert_eq!(
            (r.version.as_str(), r.url.as_str(), r.sha256.as_str()),
            ("1.0.0", "u-1.0-arm", "bb")
        );
        assert_eq!(choose(CATALOG, None, "amd64").unwrap().version, "1.2.0");
        assert_eq!(
            choose(CATALOG, Some("0.9.0"), "arm64").unwrap().url,
            "u-0.9-arm"
        );
    }

    #[test]
    fn unknown_version_or_arch_is_an_error() {
        let e = choose(CATALOG, Some("0.5.1"), "arm64").unwrap_err();
        assert!(
            e.contains("0.5.1") && e.contains("0.9.0, 1.0.0, 1.2.0, 1.3.0"),
            "{e}"
        );
        let e = choose(CATALOG, Some("1.2.0"), "arm64").unwrap_err();
        assert!(e.contains("arm64"), "{e}");
        assert!(choose(r#"{"versions":[]}"#, None, "arm64").is_err());
        let md5 = CATALOG.replace(
            "\"sha256\",\"checksum\":\"BB\"",
            "\"md5\",\"checksum\":\"BB\"",
        );
        assert!(choose(&md5, None, "arm64").unwrap_err().contains("md5"));
        assert!(choose("<html>", None, "arm64")
            .unwrap_err()
            .contains("JSON"));
    }

    #[test]
    fn fetches_verifies_and_unpacks() {
        for gzip in [true, false] {
            let data = testserver::box_file(gzip, 5000);
            let url = testserver::catalog_server(data.clone(), testserver::sha256(&data));
            let root = temp(if gzip { "fetch-gz" } else { "fetch-tar" });
            let b = fetch(
                &root,
                "sysnet4admin/Ubuntu-k8s",
                Some(&url),
                None,
                "amd64",
                &Quiet,
            )
            .unwrap();
            assert_eq!(b.version, "1.0.0");
            assert_eq!(b.base_mac.as_deref(), Some("080027000001"));
            assert_eq!(
                std::fs::read(b.path.join("disk001.vmdk")).unwrap().len(),
                5000
            );
            assert!(!b.path.with_extension("part").exists());
            // 이제 캐시에서 찾는다
            assert_eq!(
                find_cached(
                    std::slice::from_ref(&root),
                    "sysnet4admin/Ubuntu-k8s",
                    None,
                    "amd64"
                ),
                Some(b)
            );
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    #[test]
    fn wrong_checksum_leaves_nothing_behind() {
        let data = testserver::box_file(true, 5000);
        let url = testserver::catalog_server(data, "00".repeat(32));
        let root = temp("badsum");
        let e = fetch(
            &root,
            "sysnet4admin/Ubuntu-k8s",
            Some(&url),
            None,
            "amd64",
            &Quiet,
        )
        .unwrap_err();
        assert!(e.contains("SHA-256"), "{e}");
        let d = root.join("sysnet4admin-VAGRANTSLASH-Ubuntu-k8s/1.0.0/amd64");
        assert!(!d.join("virtualbox").exists() && !d.join("virtualbox.part").exists());
        let e = fetch(
            &root,
            "sysnet4admin/Ubuntu-k8s",
            Some(&format!("{url}-none")),
            None,
            "amd64",
            &Quiet,
        )
        .unwrap_err();
        assert!(e.contains("404"), "{e}");
        let _ = std::fs::remove_dir_all(&root);
    }

    const NAME: &str = "sysnet4admin/Ubuntu-k8s";

    #[test]
    fn broken_cached_folder_is_replaced() {
        let data = testserver::box_file(false, 5000);
        let url = testserver::catalog_server(data.clone(), testserver::sha256(&data));
        let root = temp("broken");
        let dest = root.join("sysnet4admin-VAGRANTSLASH-Ubuntu-k8s/1.0.0/amd64/virtualbox");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(dest.join("leftover.vmdk"), "x").unwrap();
        let b = fetch(&root, NAME, Some(&url), None, "amd64", &Quiet).unwrap();
        assert!(b.path.join("box.ovf").is_file() && !b.path.join("leftover.vmdk").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn concurrent_fetches_wait_for_each_other() {
        let data = testserver::box_file(true, 3_000_000);
        let file = testserver::Route {
            body: data.clone(),
            delay: Duration::from_millis(15),
            ..Default::default()
        };
        let hits = file.hits.clone();
        let url = testserver::catalog_with(file, testserver::sha256(&data));
        let root = temp("concurrent");
        let handles: Vec<_> = (0..2)
            .map(|i| {
                let (root, url) = (root.clone(), url.clone());
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(i * 200));
                    fetch(&root, NAME, Some(&url), None, "amd64", &Quiet)
                })
            })
            .collect();
        for h in handles {
            let b = h.join().unwrap().unwrap();
            let disk = std::fs::read(b.path.join("disk001.vmdk")).unwrap();
            assert_eq!(disk.len(), 3_000_000);
        }
        // 두 번째는 첫 번째가 받은 box를 사용한다
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 1);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn cut_connection_reports_the_cause() {
        for gzip in [true, false] {
            let data = testserver::box_file(gzip, 200_000);
            let url = testserver::catalog_with(
                testserver::Route {
                    body: data.clone(),
                    cut_half: true,
                    ..Default::default()
                },
                testserver::sha256(&data),
            );
            let root = temp(if gzip { "cut-gz" } else { "cut-tar" });
            let e = fetch(&root, NAME, Some(&url), None, "amd64", &Quiet).unwrap_err();
            assert!(e.contains("failed while downloading"), "{e}");
            assert!(
                e.to_lowercase().contains("disconnect") || e.contains("eof"),
                "{e}"
            );
            let d = root.join("sysnet4admin-VAGRANTSLASH-Ubuntu-k8s/1.0.0/amd64");
            assert!(!d.join("virtualbox").exists() && !d.join("virtualbox.part").exists());
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn proxy_follows_curl_rules() {
        let env = |vars: &'static [(&'static str, &'static str)]| {
            move |k: &str| {
                vars.iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| v.to_string())
            }
        };
        let u = "https://box.kuberneteslab.dev/sysnet4admin/Ubuntu-k8s";
        // 스킴별 변수가 ALL_PROXY보다 먼저다
        let e = env(&[
            ("ALL_PROXY", "socks5://127.0.0.1:7891"),
            ("https_proxy", "http://127.0.0.1:7890"),
        ]);
        assert_eq!(proxy_for(u, &e).as_deref(), Some("http://127.0.0.1:7890"));
        let e = env(&[
            ("ALL_PROXY", "socks5://127.0.0.1:7891"),
            ("HTTP_PROXY", "http://p:1"),
        ]);
        assert_eq!(proxy_for(u, &e).as_deref(), Some("socks5://127.0.0.1:7891"));
        // http에는 대문자 HTTP_PROXY를 보지 않는다
        let e = env(&[("HTTP_PROXY", "http://p:1")]);
        assert_eq!(proxy_for("http://example.com/x", &e), None);
        // NO_PROXY
        for np in [
            "kuberneteslab.dev",
            ".kuberneteslab.dev",
            "*.kuberneteslab.dev",
            "*",
            "a.com, box.kuberneteslab.dev",
        ] {
            let vars: &'static [(&'static str, &'static str)] = Box::leak(
                vec![
                    ("HTTPS_PROXY", "http://p:1"),
                    (
                        "NO_PROXY",
                        Box::leak(np.to_string().into_boxed_str()) as &str,
                    ),
                ]
                .into_boxed_slice(),
            );
            assert_eq!(proxy_for(u, &env(vars)), None, "{np}");
        }
        let e = env(&[("HTTPS_PROXY", "http://p:1"), ("no_proxy", "lab.dev")]);
        assert_eq!(proxy_for(u, &e).as_deref(), Some("http://p:1"));
        assert_eq!(host_of("http://user:pw@[::1]:8080/x"), "::1");
        assert_eq!(
            host_of("https://Box.Example.com:443/a?b"),
            "Box.Example.com"
        );
    }
}
