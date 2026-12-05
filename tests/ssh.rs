//! 실제 sshd로 하는 시험. 게스트 대신 비밀번호가 vagrant이고 sudo가 되는 vagrant 사용자가 있는 sshd에 접속한다.
//! `K8SLAB_SSH_TEST_PORT`(127.0.0.1의 포트)가 없으면 건너뛴다. Linux CI가 sshd를 준비해 실행하고(`.github/workflows/ci.yml`)
//! 실습 VM에도 그대로 실행할 수 있다(예: `K8SLAB_SSH_TEST_PORT=60010 cargo test --test ssh`).
//! 호스트 이름과 고정 IP 설정은 시험하는 기기를 바꾸므로 여기서 하지 않는다.

use k8slab::guest::{self, Remote, Stream};
use k8slab::ssh::Session;
use std::collections::BTreeMap;

fn session() -> Option<Session> {
    let port: u16 = std::env::var("K8SLAB_SSH_TEST_PORT").ok()?.parse().ok()?;
    Some(Session::connect(port, k8slab::ssh::KEEPALIVE_MAX).expect("sshd에 로그인하지 못했다"))
}

/// 시험들이 같은 `/tmp/vagrant-shell`을 사용하므로 1개씩 실행한다
fn serial() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// 명령을 실행하고 (종료 코드, 표준 출력, 표준 오류)
fn run(r: &mut dyn Remote, sudo: bool, cmd: &str) -> (u32, String, String) {
    let (mut o, mut e) = (Vec::new(), Vec::new());
    let code = guest::execute(r, sudo, cmd, &mut |s, d| match s {
        Stream::Out => o.extend_from_slice(d),
        Stream::Err => e.extend_from_slice(d),
    })
    .unwrap();
    (
        code,
        String::from_utf8_lossy(&o).into_owned(),
        String::from_utf8_lossy(&e).into_owned(),
    )
}

#[test]
fn shell_provisioning_like_vagrant() {
    let _serial = serial();
    let Some(mut s) = session() else {
        eprintln!("K8SLAB_SSH_TEST_PORT가 없어 건너뛴다");
        return;
    };
    // CRLF 스크립트, 줄 끝 \로 이어지는 명령, 따옴표가 든 args, 게스트 셸이 펼치는 env, 표준 입력, 종료 코드
    let script = b"#!/usr/bin/env bash\r\n\
echo \"cwd=$(pwd) home=$HOME user=$(id -un)\"\r\n\
echo joined \\\r\n  line\r\n\
echo \"args=$#|$1|$2\"\r\n\
echo \"env=$K8SLAB_A|$K8SLAB_P\"\r\n\
if read -r l; then echo \"stdin=$l\"; else echo stdin=eof; fi\r\n\
read -r l2 || echo stdin2=eof\r\n\
echo to-stderr >&2\r\n\
exit 3\r\n";
    let env = BTreeMap::from([
        ("K8SLAB_A".to_string(), "x y".to_string()),
        ("K8SLAB_P".to_string(), "$HOME/bin".to_string()),
    ]);
    let args = vec!["a b".to_string(), "q\"uote".to_string()];
    run(&mut s, true, "rm -f /tmp/vagrant-shell");
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = guest::run_shell(&mut s, script, &args, &env, &mut |st, d| match st {
        Stream::Out => out.extend_from_slice(d),
        Stream::Err => err.extend_from_slice(d),
    })
    .unwrap();
    let out = String::from_utf8_lossy(&out);
    assert_eq!(code, 3, "{out}");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(
        lines,
        [
            "cwd=/home/vagrant home=/root user=root",
            "joined line",
            "args=2|a b|q\"uote",
            "env=x y|/root/bin",
            // 베이그런트처럼 스크립트의 표준 입력에는 exit 줄과 EOF만 남는다
            "stdin=exit",
            "stdin2=eof",
        ],
        "로그인 셸의 출력이 섞이지 않아야 한다"
    );
    assert_eq!(String::from_utf8_lossy(&err).trim(), "to-stderr");
    // 베이그런트처럼 Tempfile 권한(0600)으로 올리고 root가 chmod +x 한다
    let (_, info, _) = run(&mut s, false, "stat -c '%U %a' /tmp/vagrant-shell");
    assert_eq!(info.trim(), "vagrant 711");
}

#[test]
fn copy_uploads_raw_bytes_as_vagrant() {
    let _serial = serial();
    let Some(mut s) = session() else {
        eprintln!("K8SLAB_SSH_TEST_PORT가 없어 건너뛴다");
        return;
    };
    run(
        &mut s,
        false,
        "rm -rf ~/k8slab-copy-test /tmp/k8slab-copy-test",
    );
    // 상대 경로는 홈 기준, 폴더가 없으면 만든다. 권한은 원본 파일의 권한이다(net-scp)
    let dest = guest::copy(
        &mut s,
        b"raw\r\n",
        0o755,
        "x.sh",
        "k8slab-copy-test/sub/x.sh",
    )
    .unwrap();
    assert_eq!(dest, "k8slab-copy-test/sub/x.sh");
    let (_, info, _) = run(
        &mut s,
        false,
        "stat -c '%U %a %s' ~/k8slab-copy-test/sub/x.sh",
    );
    assert_eq!(info.trim(), "vagrant 755 5");
    // `/`로 끝나면 그 폴더 안에 원본 이름으로 둔다
    let dest = guest::copy(&mut s, b"a", 0o644, "dir/y.txt", "/tmp/k8slab-copy-test/").unwrap();
    assert_eq!(dest, "/tmp/k8slab-copy-test/y.txt");
    let (_, body, _) = run(
        &mut s,
        false,
        "stat -c %a /tmp/k8slab-copy-test/y.txt; cat /tmp/k8slab-copy-test/y.txt",
    );
    assert_eq!(body, "644\na");
    run(
        &mut s,
        false,
        "rm -rf ~/k8slab-copy-test /tmp/k8slab-copy-test",
    );
}

#[test]
fn sudo_and_exit_codes() {
    let _serial = serial();
    let Some(mut s) = session() else {
        eprintln!("K8SLAB_SSH_TEST_PORT가 없어 건너뛴다");
        return;
    };
    assert_eq!(run(&mut s, false, "id -un").1.trim(), "vagrant");
    let (code, out, _) = run(&mut s, true, "id -un; echo $HOME; exit 5");
    assert_eq!((code, out.as_str()), (5, "root\n/root\n"));
}

#[test]
fn background_jobs_do_not_hold_the_command() {
    let _serial = serial();
    let Some(mut s) = session() else {
        eprintln!("K8SLAB_SSH_TEST_PORT가 없어 건너뛴다");
        return;
    };
    // 강의 스크립트(extra_k8s_pkgs.sh 등)는 (sleep 540 && kubectl apply ...)& 처럼 작업을 띄워 두고 끝난다.
    // 베이그런트는 종료 코드를 받으면 채널을 닫고 다음으로 넘어간다
    run(&mut s, true, "rm -f /tmp/k8slab-bg-done");
    let start = std::time::Instant::now();
    let mut out = Vec::new();
    let code = guest::run_shell(
        &mut s,
        b"echo start\n(sleep 3; touch /tmp/k8slab-bg-done; echo late) &\necho end\n",
        &[],
        &BTreeMap::new(),
        &mut |_, d| out.extend_from_slice(d),
    )
    .unwrap();
    assert_eq!(code, 0);
    assert!(start.elapsed().as_secs() < 4, "{:?}", start.elapsed());
    assert_eq!(String::from_utf8_lossy(&out), "start\nend\n");
    // 같은 연결로 다음 명령을 실행할 수 있다
    assert_eq!(run(&mut s, false, "echo next").1, "next\n");
    // 띄워 둔 작업은 계속 실행된다
    std::thread::sleep(std::time::Duration::from_secs(5));
    let (code, _, _) = run(
        &mut s,
        true,
        "test -e /tmp/k8slab-bg-done && rm /tmp/k8slab-bg-done",
    );
    assert_eq!(code, 0, "백그라운드 작업이 끝까지 실행되지 않았다");
}

#[test]
fn large_upload_that_fails_early_returns_an_error() {
    let _serial = serial();
    if session().is_none() {
        eprintln!("K8SLAB_SSH_TEST_PORT가 없어 건너뛴다");
        return;
    }
    // 받는 쪽이 입력을 다 읽기 전에 끝나도(권한 없음) 멈추지 않고 오류를 돌려준다
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut s = session().unwrap();
        let big = vec![b'x'; 3_000_000];
        let _ = tx.send(guest::upload(
            &mut s,
            &big,
            "/etc/k8slab-no-permission",
            0o644,
        ));
    });
    let r = rx
        .recv_timeout(std::time::Duration::from_secs(30))
        .expect("30초 안에 끝나지 않았다");
    let err = r.unwrap_err();
    assert!(err.contains("Permission denied"), "{err}");
}

#[test]
fn system_ssh_with_k8slab_key_like_vagrant_ssh_c() {
    let _serial = serial();
    let Some(mut s) = session() else {
        eprintln!("K8SLAB_SSH_TEST_PORT가 없어 건너뛴다");
        return;
    };
    let port: u16 = std::env::var("K8SLAB_SSH_TEST_PORT")
        .unwrap()
        .parse()
        .unwrap();
    let dir = std::env::temp_dir().join(format!("k8slab-sshkey-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let key = dir.join("id_ed25519");
    let public = k8slab::sshcmd::ensure_key(&key).unwrap();
    assert!(public.starts_with("ssh-ed25519 ") && public.ends_with(" k8slab"));
    // 2번 넣어도 1줄만 남는다
    k8slab::sshcmd::install_key(&mut s, &public).unwrap();
    k8slab::sshcmd::install_key(&mut s, &public).unwrap();
    let (_, n, _) = run(
        &mut s,
        false,
        &format!("grep -cxF '{public}' ~/.ssh/authorized_keys"),
    );
    assert_eq!(n.trim(), "1");

    // 시스템 ssh로 실행한다. 표준 입력이 터미널이 아니므로 원격 터미널 없이 실행된다
    let ssh = |cmd: &str, input: &str| {
        let mut child = std::process::Command::new("ssh")
            .args(k8slab::sshcmd::args(port, &key, Some(cmd)))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("ssh를 실행하지 못했다");
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
        )
    };
    // 종료 코드, 표준 입력 전달(`bash -s` < 파일), 따옴표, 로그인 셸
    assert_eq!(ssh("exit 7", "").0, 7);
    assert_eq!(
        ssh("bash -s", "echo from-stdin\n"),
        (0, "from-stdin\n".into())
    );
    assert_eq!(
        ssh("echo 'a  b' \"$HOME\" $0", ""),
        (0, "a  b /home/vagrant bash\n".into())
    );
    let _ = std::fs::remove_dir_all(&dir);
}
