//! 게스트(VM 안)에서 하는 일: 명령 실행, 파일 올리기, 호스트 이름과 고정 IP 설정, 셸 프로비저닝.
//! 베이그런트 2.4.9가 보내는 명령과 표준 입력을 그대로 보낸다. 근거는 `docs/up.md`의 "흐름" 7과 "프로비저닝"에 있다.
//! 명령의 문자열은 베이그런트에서 온 것이다. 저작권 표시와 라이선스(MIT)는 `THIRD-PARTY-NOTICES.md`에 있다.
//! SSH 연결은 [`Remote`]로 받아 시험에서는 가짜로 바꾼다.

use std::collections::BTreeMap;
use std::net::Ipv4Addr;
use std::time::Duration;

/// 출력 종류
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    Out,
    Err,
}

/// SSH 연결 1개
pub trait Remote {
    /// exec 요청으로 `command`를 실행하고 `stdin`을 보낸 뒤 입력을 닫는다(EOF). 출력은 받는 대로 `out`에 넘기고
    /// 종료 코드를 돌려준다
    fn exec(
        &mut self,
        command: &str,
        stdin: &[u8],
        out: &mut dyn FnMut(Stream, &[u8]),
    ) -> Result<u32, String>;
}

/// 로그인 셸이 먼저 찍는 출력(배너 등)과 명령의 출력을 나누는 표시. 베이그런트와 같은 값이다
/// (`communicators/ssh/communicator.rb`의 `CMD_GARBAGE_MARKER`)
pub(crate) const MARKER: &str = "41e57d38-b4f7-4e46-9c38-13873d338b86-vagrant-ssh";

/// 셸 프로비저닝 스크립트를 올리는 곳(`provisioners/shell/provisioner.rb`의 `upload_path`)
const UPLOAD_PATH: &str = "/tmp/vagrant-shell";

const NETPLAN: &str = "/etc/netplan/50-vagrant.yaml";

/// 표시가 나올 때까지 출력을 모아 두었다가 버린다
#[derive(Default)]
struct MarkerFilter {
    found: bool,
    buf: Vec<u8>,
}

impl MarkerFilter {
    /// 넘길 출력. 표시가 아직 나오지 않았으면 빈 값
    fn feed(&mut self, data: &[u8]) -> Vec<u8> {
        if self.found {
            return data.to_vec();
        }
        self.buf.extend_from_slice(data);
        let m = MARKER.as_bytes();
        match self.buf.windows(m.len()).position(|w| w == m) {
            Some(pos) => {
                self.found = true;
                self.buf.split_off(pos + m.len())
            }
            None => Vec::new(),
        }
    }
}

/// 베이그런트 SSH 통신기의 `execute`와 같다. `bash -l`(sudo면 `sudo -E -H bash -l`)을 PTY 없이 실행하고 명령은 표준
/// 입력으로 보낸다. bash는 파이프에서 1바이트씩 읽으므로 명령이 실행될 때 그 표준 입력에는 `exit` 줄과 EOF만 남는다.
/// 그래서 묻는 명령(`cp -i` 등)이 멈추지 않는다
pub fn execute(
    r: &mut dyn Remote,
    sudo: bool,
    command: &str,
    out: &mut dyn FnMut(Stream, &[u8]),
) -> Result<u32, String> {
    let shell = if sudo {
        "sudo -E -H bash -l"
    } else {
        "bash -l"
    };
    let stdin = format!(
        "export TERM=\"vt100\"\nprintf '{MARKER}'\n(>&2 printf '{MARKER}')\n{command}\nexit\n"
    );
    let mut filters = [MarkerFilter::default(), MarkerFilter::default()];
    r.exec(shell, stdin.as_bytes(), &mut |s, data| {
        let d = filters[s as usize].feed(data);
        if !d.is_empty() {
            out(s, &d);
        }
    })
}

/// 실행하고 종료 코드가 0이 아니면 출력과 함께 오류로 알린다
fn run(r: &mut dyn Remote, sudo: bool, command: &str) -> Result<String, String> {
    let mut output = Vec::new();
    let code = execute(r, sudo, command, &mut |_, d| output.extend_from_slice(d))?;
    let output = String::from_utf8_lossy(&output).into_owned();
    if code != 0 {
        return Err(format!(
            "Guest command failed with exit code {code}:\n{command}\n{}",
            output.trim_end()
        ));
    }
    Ok(output)
}

/// 성공하는지만 본다(베이그런트 `test`)
fn test(r: &mut dyn Remote, command: &str) -> Result<bool, String> {
    Ok(execute(r, false, command, &mut |_, _| {})? == 0)
}

/// 작은따옴표로 감싼다
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// 베이그런트 `quote_and_escape`: 큰따옴표로 감싸고 안의 `"`는 `"\""`로 바꾼다. 그래서 `$PATH`는 게스트 셸이 펼친다
pub fn quote_and_escape(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\\\"\""))
}

/// Ruby `File.dirname`
fn dirname(path: &str) -> &str {
    let p = path.trim_end_matches('/');
    match p.rfind('/') {
        None => ".",
        Some(0) => "/",
        Some(i) => p[..i].trim_end_matches('/'),
    }
}

/// Ruby `File.basename`
fn basename(path: &str) -> &str {
    let p = path.trim_end_matches(['/', '\\']);
    p.rsplit(['/', '\\']).next().unwrap_or(p)
}

/// 파일을 SSH 사용자(vagrant)로 올린다. 베이그런트처럼 먼저 `mkdir -p "<폴더>"`를 실행한다
/// (`communicators/ssh/communicator.rb`의 `upload`, `create_remote_directory`). 상대 경로는 홈 기준이다.
/// 베이그런트는 SCP를 사용하고 k8slab은 `cat`으로 받는다. `mode`는 SCP가 보내는 원본 파일의 권한이다
pub fn upload(r: &mut dyn Remote, content: &[u8], dest: &str, mode: u32) -> Result<(), String> {
    run(r, false, &format!("mkdir -p \"{}\"", dirname(dest)))?;
    let mut err = Vec::new();
    let code = r.exec(&upload_command(dest, mode), content, &mut |s, d| {
        if s == Stream::Err {
            err.extend_from_slice(d);
        }
    })?;
    if code != 0 {
        return Err(format!(
            "Could not upload the file to {dest}: {}",
            String::from_utf8_lossy(&err).trim_end()
        ));
    }
    Ok(())
}

/// 파일을 받는 명령. SCP(`scp -t`)처럼 새 파일은 원본 권한에서 umask를 뺀 권한으로 만들고 이미 있는 파일은 권한을
/// 그대로 둔다. 베이그런트(net-scp)는 원본 파일의 권한을 보낸다. 셸 프로비저닝 스크립트처럼 Ruby `Tempfile`로 만든
/// 파일은 0600이다
fn upload_command(dest: &str, mode: u32) -> String {
    let d = sh_quote(dest);
    format!(
        "m=$(printf '%o' $(( 0{mode:o} & ~0$(umask) ))) && if [ -e {d} ]; then cat > {d}; else cat > {d} && chmod \"$m\" {d}; fi"
    )
}

/// Ruby `Tempfile`이 만드는 파일의 권한. 베이그런트는 스크립트와 netplan 내용을 이 파일에 넣어 올린다
const TEMPFILE_MODE: u32 = 0o600;

/// 게스트 경로를 셸로 펼친다(`~` 등). 베이그런트 `guests/linux/cap/shell_expand_guest_path.rb`와 같다
fn expand_guest_path(r: &mut dyn Remote, path: &str) -> Result<String, String> {
    let mut out = Vec::new();
    execute(
        r,
        false,
        &format!("echo; printf {}", path.replace(' ', "\\ ")),
        &mut |s, d| {
            if s == Stream::Out {
                out.extend_from_slice(d);
            }
        },
    )?;
    let out = String::from_utf8_lossy(&out);
    match out.split('\n').rfind(|l| !l.is_empty()) {
        Some(l) => Ok(l.to_string()),
        None => Err(format!("Could not expand the guest path: {path}")),
    }
}

/// 호스트 이름을 바꾼다. `hostname -f`가 이미 같으면 아무것도 하지 않는다(`guests/debian/cap/change_host_name.rb`,
/// `lib/vagrant/util/guest_hosts.rb`). 이 box는 systemd, `hostnamectl`, systemd-networkd를 사용하므로 그 경로만 둔다.
/// 바꿨으면 true
pub fn change_host_name(r: &mut dyn Remote, name: &str) -> Result<bool, String> {
    if test(r, &format!("hostname -f | grep '^{name}$'"))? {
        return Ok(false);
    }
    let basename = name.split('.').next().unwrap_or(name);
    run(
        r,
        true,
        &format!(
            "grep -w '{name}' /etc/hosts || {{\n  for i in 1 2 3 4 5; do\n    grep -w \"127.0.${{i}}.1\" /etc/hosts || {{\n      echo \"127.0.${{i}}.1 {name} {basename}\" >> /etc/hosts\n      break\n    }}\n  done\n}}"
        ),
    )?;
    run(
        r,
        true,
        &format!(
            "# Set the hostname\necho '{basename}' > /etc/hostname\n\n# Update mailname\necho '{name}' > /etc/mailname\n"
        ),
    )?;
    run(r, true, &format!("hostnamectl set-hostname '{basename}'"))?;
    run(r, true, "systemctl restart systemd-networkd.service")?;
    Ok(true)
}

/// 베이그런트가 netplan에 적는 내용(Ruby `to_yaml` 결과와 같다). 넷마스크는 베이그런트 기본값 255.255.255.0이다
pub fn netplan_yaml(ip: Ipv4Addr) -> String {
    format!(
        "---\nnetwork:\n  version: 2\n  renderer: networkd\n  ethernets:\n    eth1:\n      addresses:\n      - {ip}/24\n"
    )
}

/// 호스트 전용 네트워크(eth1)에 고정 IP를 준다(`guests/debian/cap/configure_networks.rb`의 `configure_netplan`).
/// box가 NIC 이름을 eth0, eth1로 고정한다
pub fn configure_network(r: &mut dyn Remote, ip: Ipv4Addr, now: u64) -> Result<(), String> {
    let tmp = format!("/tmp/vagrant-network-entry-{now}");
    upload(r, netplan_yaml(ip).as_bytes(), &tmp, TEMPFILE_MODE)?;
    run(
        r,
        true,
        &format!(
            "mv -f '{tmp}' '{NETPLAN}'\nchown root:root '{NETPLAN}'\nchmod 0644 '{NETPLAN}'\nnetplan apply"
        ),
    )?;
    Ok(())
}

/// 꽂은 CPU를 켠다(CPU 1번부터 `cpus - 1`번까지). 이 box(Ubuntu 24.04)는 CPU를 꽂아도 스스로 켜지 않는다
/// (`ACPI: CPU1 has been hot-added`만 남는다). 꽂은 CPU의 sysfs 항목이 생길 때까지 30초까지 기다린다. 켠 뒤 켜진 CPU가
/// 0번부터 `cpus - 1`번까지가 아니면 실패다
pub fn online_cpus(r: &mut dyn Remote, cpus: u32) -> Result<(), String> {
    let last = cpus.saturating_sub(1);
    run(
        r,
        true,
        &format!(
            "for i in $(seq 1 {last}); do\n  c=/sys/devices/system/cpu/cpu$i\n  for t in $(seq 1 30); do [ -e $c/online ] && break; sleep 1; done\n  [ \"$(cat $c/online 2>/dev/null)\" = 1 ] || echo 1 > $c/online\ndone\n[ \"$(cat /sys/devices/system/cpu/online)\" = \"0-{last}\" ]"
        ),
    )
    .map(|_| ())
}

/// 정상 종료할 때 게스트의 systemd가 서비스와 컨테이너 하나를 기다리는 시간. 쿠버네티스가 파드를 지울 때 기다리는 기본
/// 시간(`terminationGracePeriodSeconds`)과 같다. `halt`가 기다리는 시간(`graceful_halt`)보다 짧아야 한다
pub const STOP_WAIT: Duration = Duration::from_secs(30);

/// 정상 종료를 보낸다. 종료하며 연결이 끊기므로 결과는 보지 않는다(베이그런트도 무시한다).
///
/// 종료 신호를 받고도 끝나지 않는 컨테이너가 있으면 systemd는 기본값인 1분 30초까지 기다린다. 그러면 `halt`가 먼저 전원을
/// 끊으므로 끄기 직전에 이 시간을 [`STOP_WAIT`]으로 줄인다. systemd는 `daemon-reload`에서 이 값을 다시 읽어 이미 실행 중인
/// 컨테이너에도 적용한다. `/run`에 적으므로 다음 부팅에는 남지 않는다. 줄이지 못해도 종료는 보낸다.
///
/// `daemon-reload`는 kubelet이 만든 `kubepods.slice`에서 `Conflicts=shutdown.target`을 없앤다(systemd 255, 만들 때
/// `DefaultDependencies=no`를 주기 때문이다). 그러면 파드가 다른 서비스와 함께 종료 신호를 받지 못하고 맨 끝에 받는다.
/// 그래서 그 설정을 함께 적어 끄는 순서를 그대로 둔다. 이 slice가 없는 VM에서는 아무 일도 하지 않는다
pub fn power_off(r: &mut dyn Remote) {
    let command = format!(
        "r=/run/systemd\nmkdir -p $r/system.conf.d $r/system/kubepods.slice.d && printf '[Manager]\\nDefaultTimeoutStopSec={}s\\n' > $r/system.conf.d/k8slab.conf && printf '[Unit]\\nConflicts=shutdown.target\\nBefore=shutdown.target\\n' > $r/system/kubepods.slice.d/k8slab.conf && timeout 20 systemctl daemon-reload\nsystemctl poweroff",
        STOP_WAIT.as_secs()
    );
    let _ = execute(r, true, &command, &mut |_, _| {});
}

/// 아직 디스크에 기록하지 않은 내용을 모두 기록하게 한다. 실패해도 넘어간다
pub fn flush_disk(r: &mut dyn Remote) {
    let _ = execute(r, false, "timeout 30 sync", &mut |_, _| {});
}

/// 저장된 상태에서 다시 실행한 VM을 지금에 맞춘다(`docs/up.md`의 "저장된 상태에서 시작하기"). VM은 저장한 때에서 이어지므로 그때의
/// 시계와 연결을 그대로 갖고 있다. 실패해도 넘어간다. 그대로 두어도 대부분 스스로 풀리고 시간이 더 걸릴 뿐이다
///
/// - 시계가 늦으면 호스트의 시각(`now`)으로 맞춘다. 시계가 바뀌면 systemd-timesyncd가 바로 NTP로 다시 맞춘다
/// - 다른 노드와의 TCP 연결을 끊는다. 노드마다 저장한 때가 달라 서로 맞지 않는 연결인데 kubelet은 40초쯤 지나야 안다. SSH는 NAT로
///   들어오므로 끊기지 않는다
/// - 호스트의 주소를 새로 묻는다(ARP). Windows는 VM이 꺼진 동안 답이 없던 주소를 다시 묻는 간격을 늘리는데, VM이 먼저 물으면 바로 안다
pub fn after_resume(r: &mut dyn Remote, ip: Option<Ipv4Addr>, now: u64) {
    let mut command = format!("[ \"$(date +%s)\" -ge {now} ] || date -s @{now} >/dev/null");
    if let Some(ip) = ip {
        let [a, b, c, _] = ip.octets();
        let net = format!("{a}.{b}.{c}");
        command += &format!(
            "\nss -tK dst {net}.0/24 and not dst {ip} >/dev/null\nip neigh flush to {net}.1\nping -c 1 -W 1 {net}.1 >/dev/null 2>&1 &"
        );
    }
    let _ = execute(r, true, &command, &mut |_, _| {});
}

/// 스크립트의 CRLF를 LF로 바꾼다. 파일 끝의 CR도 LF로 바꾼다.
///
/// 베이그런트(`gsub(/\r\n?$/, "\n")`)는 다음 줄이 이어지는 CRLF를 LF 2개로 바꾼다. 그러면 줄 끝 `\`로 이어지는 명령이
/// 끊긴다. 강의 저장소에는 `.gitattributes`가 없어 Windows에서 클론하면 스크립트가 CRLF가 되고 프로비저닝 스크립트 93개 중
/// 55개가 줄 끝 `\`를 사용한다. k8slab은 LF 1개로 바꿔 LF로 클론했을 때와 같은 결과를 낸다
pub fn crlf_to_lf(script: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(script.len());
    let mut i = 0;
    while i < script.len() {
        let c = script[i];
        if c == b'\r' && (i + 1 == script.len() || script[i + 1] == b'\n') {
            out.push(b'\n');
            i += if i + 1 == script.len() { 1 } else { 2 };
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

/// 셸 프로비저너가 sudo로 실행하는 명령(`provisioners/shell/provisioner.rb`의 `provision_ssh`)
pub fn shell_command(args: &[String], env: &BTreeMap<String, String>) -> String {
    let mut c = format!("chmod +x '{UPLOAD_PATH}' &&");
    if !env.is_empty() {
        let env: Vec<String> = env
            .iter()
            .map(|(k, v)| format!("{k}={}", quote_and_escape(v)))
            .collect();
        c += " ";
        c += &env.join(" ");
    }
    c += " ";
    c += UPLOAD_PATH;
    for a in args {
        c += " ";
        c += &quote_and_escape(a);
    }
    c
}

/// 셸 프로비저닝 1개(script 또는 inline). 스크립트를 올리고 vagrant 소유로 바꾼 뒤 root로 실행한다. 종료 코드를 돌려준다
pub fn run_shell(
    r: &mut dyn Remote,
    script: &[u8],
    args: &[String],
    env: &BTreeMap<String, String>,
    out: &mut dyn FnMut(Stream, &[u8]),
) -> Result<u32, String> {
    upload(r, &crlf_to_lf(script), UPLOAD_PATH, TEMPFILE_MODE)?;
    // 베이그런트도 이 명령의 실패는 넘어간다(error_check: false)
    execute(
        r,
        true,
        &format!("chown -R vagrant {UPLOAD_PATH}"),
        &mut |_, _| {},
    )?;
    execute(r, true, &shell_command(args, env), out)
}

/// 파일 1개를 그대로 올린다(`provisioners/file/provisioner.rb`). `to`가 `/`로 끝나면 그 폴더 안에 원본 이름으로 둔다.
/// `mode`는 원본 파일의 권한이다([`local_mode`]). 올린 경로를 돌려준다
pub fn copy(
    r: &mut dyn Remote,
    content: &[u8],
    mode: u32,
    source: &str,
    to: &str,
) -> Result<String, String> {
    let mut dest = expand_guest_path(r, to)?;
    if dest.ends_with('/') {
        dest += basename(source);
    }
    upload(r, content, &dest, mode)?;
    Ok(dest)
}

/// 호스트 파일의 권한. net-scp가 보내는 값과 같다. Windows에서 Ruby는 일반 파일을 0644(읽기 전용이면 0444)로 알린다
pub fn local_mode(meta: &std::fs::Metadata) -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o777
    }
    #[cfg(not(unix))]
    {
        if meta.permissions().readonly() {
            0o444
        } else {
            0o644
        }
    }
}

/// 출력을 줄 단위로 모아 넘긴다(베이그런트 `LineBuffer`). 노드 이름은 화면(`progress.rs`)이 붙인다
pub struct LinePrinter<'a> {
    bufs: [Vec<u8>; 2],
    write: Box<dyn FnMut(&str) + 'a>,
}

impl<'a> LinePrinter<'a> {
    pub fn new(write: impl FnMut(&str) + 'a) -> Self {
        LinePrinter {
            bufs: [Vec::new(), Vec::new()],
            write: Box::new(write),
        }
    }

    pub fn feed(&mut self, s: Stream, data: &[u8]) {
        let buf = &mut self.bufs[s as usize];
        buf.extend_from_slice(data);
        while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = buf.drain(..=pos).collect();
            let text = String::from_utf8_lossy(&line[..line.len() - 1]);
            (self.write)(text.trim_end_matches('\r'));
        }
    }

    /// 줄바꿈 없이 끝난 나머지를 보여 준다
    pub fn flush(&mut self) {
        for i in 0..2 {
            let rest = std::mem::take(&mut self.bufs[i]);
            if !rest.is_empty() {
                (self.write)(&String::from_utf8_lossy(&rest));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 보낸 명령과 표준 입력을 적어 두고 정해 둔 응답을 돌려주는 가짜 연결
    struct Fake {
        sent: Vec<(String, String)>,
        /// (표준 입력에 이 글자가 들어 있으면, 종료 코드, 표준 출력)
        replies: Vec<(&'static str, u32, &'static str)>,
    }

    impl Remote for Fake {
        fn exec(
            &mut self,
            command: &str,
            stdin: &[u8],
            out: &mut dyn FnMut(Stream, &[u8]),
        ) -> Result<u32, String> {
            let stdin = String::from_utf8_lossy(stdin).into_owned();
            let reply = self.replies.iter().find(|(k, _, _)| stdin.contains(k));
            self.sent.push((command.to_string(), stdin));
            let (code, text) = reply.map(|r| (r.1, r.2)).unwrap_or((0, ""));
            // 로그인 셸 배너와 표시를 섞고 7바이트씩 나눠 보낸다
            let all = format!("Welcome banner\n{MARKER}{text}");
            for chunk in all.as_bytes().chunks(7) {
                out(Stream::Out, chunk);
            }
            Ok(code)
        }
    }

    fn fake(replies: Vec<(&'static str, u32, &'static str)>) -> Fake {
        Fake {
            sent: Vec::new(),
            replies,
        }
    }

    #[test]
    fn power_off_shortens_the_stop_timeout_first() {
        let mut f = fake(vec![]);
        power_off(&mut f);
        assert_eq!(f.sent.len(), 1);
        let (shell, stdin) = &f.sent[0];
        assert_eq!(shell, "sudo -E -H bash -l");
        let at = |s: &str| stdin.find(s).unwrap_or_else(|| panic!("{s}: {stdin}"));
        // 셸의 printf가 줄을 바꾸므로 `\\n` 그대로 보낸다
        assert!(at("'[Manager]\\nDefaultTimeoutStopSec=30s\\n'") < at("systemctl daemon-reload"));
        assert!(at("'[Unit]\\nConflicts=shutdown.target\\n") < at("systemctl daemon-reload"));
        // 시간을 줄이지 못해도 종료는 보내도록 줄을 나눈다
        assert!(at("systemctl daemon-reload\n") < at("\nsystemctl poweroff\n"));
    }

    #[test]
    fn after_resume_sets_the_clock_and_drops_connections_to_other_nodes() {
        let mut f = fake(vec![]);
        after_resume(&mut f, Some(Ipv4Addr::new(192, 168, 1, 101)), 1700000000);
        assert_eq!(f.sent.len(), 1);
        let (shell, stdin) = &f.sent[0];
        assert_eq!(shell, "sudo -E -H bash -l");
        let at = |s: &str| stdin.find(s).unwrap_or_else(|| panic!("{s}: {stdin}"));
        // 시계는 늦을 때만 맞춘다
        assert!(at("\n[ \"$(date +%s)\" -ge 1700000000 ] || date -s @1700000000 ") < at("ss -tK"));
        at("\nss -tK dst 192.168.1.0/24 and not dst 192.168.1.101 ");
        // 방화벽이 ping을 막으면 1초 걸리므로 기다리지 않는다
        assert!(at("\nip neigh flush to 192.168.1.1\n") < at("\nping -c 1 -W 1 192.168.1.1 >"));
        at(" &\nexit\n");

        // 실습 네트워크가 없는 VM은 시계만 맞춘다
        let mut f = fake(vec![]);
        after_resume(&mut f, None, 1700000000);
        assert!(f.sent[0].1.contains("date -s") && !f.sent[0].1.contains("ss -tK"));
    }

    #[test]
    fn execute_sends_what_vagrant_sends_and_drops_the_banner() {
        let mut f = fake(vec![("echo hi", 0, "hi\n")]);
        let mut got = Vec::new();
        let code = execute(&mut f, true, "echo hi", &mut |_, d| {
            got.extend_from_slice(d)
        })
        .unwrap();
        assert_eq!(code, 0);
        assert_eq!(got, b"hi\n");
        assert_eq!(f.sent[0].0, "sudo -E -H bash -l");
        assert_eq!(
            f.sent[0].1,
            format!(
                "export TERM=\"vt100\"\nprintf '{MARKER}'\n(>&2 printf '{MARKER}')\necho hi\nexit\n"
            )
        );
        execute(&mut f, false, "true", &mut |_, _| {}).unwrap();
        assert_eq!(f.sent[1].0, "bash -l");
    }

    #[test]
    fn shell_command_quotes_like_vagrant() {
        let env = BTreeMap::from([("PATH".to_string(), "$PATH:/usr/local/bin".to_string())]);
        let args = vec!["1.35.0".to_string(), "a \"b\"".to_string()];
        assert_eq!(
            shell_command(&args, &env),
            r#"chmod +x '/tmp/vagrant-shell' && PATH="$PATH:/usr/local/bin" /tmp/vagrant-shell "1.35.0" "a "\""b"\""""#
        );
        assert_eq!(
            shell_command(&[], &BTreeMap::new()),
            "chmod +x '/tmp/vagrant-shell' && /tmp/vagrant-shell"
        );
    }

    #[test]
    fn crlf_becomes_one_lf() {
        assert_eq!(crlf_to_lf(b"a \\\r\n  b\r\nc\r"), b"a \\\n  b\nc\n");
        assert_eq!(crlf_to_lf(b"x\ry\r\r\n"), b"x\ry\r\n");
        assert_eq!(crlf_to_lf(b"lf\n"), b"lf\n");
    }

    #[test]
    fn run_shell_uploads_then_runs_as_root() {
        let mut f = fake(vec![("/tmp/vagrant-shell \"3\"", 7, "")]);
        let code = run_shell(
            &mut f,
            b"echo 1\r\n",
            &["3".into()],
            &BTreeMap::new(),
            &mut |_, _| {},
        )
        .unwrap();
        assert_eq!(code, 7);
        let sent: Vec<_> = f
            .sent
            .iter()
            .map(|(c, i)| (c.as_str(), i.as_str()))
            .collect();
        assert!(sent[0].1.contains("mkdir -p \"/tmp\""));
        assert_eq!(
            sent[1],
            (
                upload_command("/tmp/vagrant-shell", 0o600).as_str(),
                "echo 1\n"
            )
        );
        assert!(
            sent[2].0.starts_with("sudo")
                && sent[2].1.contains("chown -R vagrant /tmp/vagrant-shell")
        );
        assert!(sent[3]
            .1
            .contains("chmod +x '/tmp/vagrant-shell' && /tmp/vagrant-shell \"3\""));
    }

    #[test]
    fn hostname_is_left_alone_when_it_matches() {
        let mut f = fake(vec![("hostname -f", 0, "cp-k8s\n")]);
        assert!(!change_host_name(&mut f, "cp-k8s").unwrap());
        assert_eq!(f.sent.len(), 1);

        let mut f = fake(vec![("hostname -f", 1, "")]);
        assert!(change_host_name(&mut f, "cp-k8s").unwrap());
        let stdin: Vec<_> = f.sent.iter().map(|s| s.1.as_str()).collect();
        assert!(stdin[1].contains("grep -w 'cp-k8s' /etc/hosts || {"));
        assert!(stdin[1].contains("echo \"127.0.${i}.1 cp-k8s cp-k8s\" >> /etc/hosts"));
        assert!(
            stdin[2].contains("echo 'cp-k8s' > /etc/hostname")
                && stdin[2].contains("echo 'cp-k8s' > /etc/mailname")
        );
        assert!(stdin[3].contains("hostnamectl set-hostname 'cp-k8s'"));
        assert!(stdin[4].contains("systemctl restart systemd-networkd.service"));
    }

    #[test]
    fn network_writes_the_same_netplan_file() {
        let mut f = fake(vec![]);
        configure_network(&mut f, "192.168.1.10".parse().unwrap(), 1700000000).unwrap();
        assert_eq!(
            f.sent[1],
            (
                upload_command("/tmp/vagrant-network-entry-1700000000", 0o600),
                "---\nnetwork:\n  version: 2\n  renderer: networkd\n  ethernets:\n    eth1:\n      addresses:\n      - 192.168.1.10/24\n".to_string()
            )
        );
        assert!(f.sent[2].1.contains(
            "mv -f '/tmp/vagrant-network-entry-1700000000' '/etc/netplan/50-vagrant.yaml'\nchown root:root '/etc/netplan/50-vagrant.yaml'\nchmod 0644 '/etc/netplan/50-vagrant.yaml'\nnetplan apply"
        ));
    }

    #[test]
    fn copy_expands_the_guest_path() {
        let mut f = fake(vec![("printf auto_pass.sh", 0, "\nauto_pass.sh")]);
        assert_eq!(
            copy(&mut f, b"x\r\n", 0o755, "auto_pass.sh", "auto_pass.sh").unwrap(),
            "auto_pass.sh"
        );
        assert!(f.sent[1].1.contains("mkdir -p \".\""));
        assert_eq!(
            f.sent[2],
            (upload_command("auto_pass.sh", 0o755), "x\r\n".to_string())
        );

        let mut f = fake(vec![("printf /tmp/dir/", 0, "\n/tmp/dir/")]);
        assert_eq!(
            copy(&mut f, b"", 0o644, "sub/a.sh", "/tmp/dir/").unwrap(),
            "/tmp/dir/a.sh"
        );
    }

    #[test]
    fn paths_like_ruby() {
        assert_eq!(dirname("auto_pass.sh"), ".");
        assert_eq!(dirname("/tmp/x"), "/tmp");
        assert_eq!(dirname("/x"), "/");
        assert_eq!(dirname("a/b/"), "a");
        assert_eq!(basename("sub/a.sh"), "a.sh");
    }

    #[test]
    fn prints_whole_lines() {
        let mut lines = Vec::new();
        let mut p = LinePrinter::new(|l| lines.push(l.to_string()));
        p.feed(Stream::Out, b"one\ntw");
        p.feed(Stream::Err, b"err\r\n");
        p.feed(Stream::Out, b"o\nthree");
        p.flush();
        drop(p);
        assert_eq!(lines, ["one", "err", "two", "three"]);
    }
}
