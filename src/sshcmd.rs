//! `k8slab ssh`. 베이그런트처럼 시스템의 `ssh` 클라이언트를 실행한다(`docs/commands.md`의 정한 것 1, 2).
//! 키는 k8slab이 1번 만들고(`~/.k8slab/ssh/id_ed25519`) 접속하기 전에 box의 비밀번호로 로그인해 VM에 넣는다.
//! `ssh` 옵션은 베이그런트에서 온 것이다. 저작권 표시와 라이선스(MIT)는 `THIRD-PARTY-NOTICES.md`에 있다.

use crate::boxes;
use crate::guest::{self, Remote};
use std::path::{Path, PathBuf};
use std::process::Command;

/// k8slab의 SSH 키
pub fn key_path() -> Result<PathBuf, String> {
    let home = boxes::home().ok_or("Could not find the home folder.")?;
    Ok(home.join(".k8slab").join("ssh").join("id_ed25519"))
}

const NO_OPENSSH: &str =
    "Could not find the OpenSSH client (ssh, ssh-keygen). macOS includes it. On Windows, run \
                          `start ms-settings:optionalfeatures` and add OpenSSH Client.";

/// 키가 없으면 `ssh-keygen`으로 만든다. 공개 키(1줄)를 돌려준다. `ssh-keygen`이 만든 파일은 Windows에서도 OpenSSH가 받는
/// 권한으로 만들어진다.
///
/// 자동화 스크립트가 `ssh -c`를 동시에 실행해도 1번만 만들도록 `<키>.lock`을 잠근다. 개인 키와 공개 키 중 하나라도 없으면(만드는
/// 도중 중단) 둘 다 다시 만든다. `ssh-keygen`의 입출력은 터미널에 연결하지 않는다(`ssh -c`의 출력과 표준 입력을 건드리지
/// 않는다). macOS와 Linux에서는 베이그런트처럼 접속할 때마다 개인 키 권한을 0600으로 맞춘다(권한이 넓으면 ssh가 키를
/// 사용하지 않고 비밀번호를 묻는다)
pub fn ensure_key(key: &Path) -> Result<String, String> {
    let dir = key.parent().ok_or("The SSH key path has no folder.")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("failed to create {}: {e}", dir.display()))?;
    let public = key.with_extension("pub");
    let lock_path = key.with_extension("lock");
    let lock = std::fs::File::create(&lock_path)
        .map_err(|e| format!("failed to create {}: {e}", lock_path.display()))?;
    lock.lock()
        .map_err(|e| format!("failed to lock {}: {e}", lock_path.display()))?;
    if !(key.is_file() && public.is_file()) {
        let _ = std::fs::remove_file(key);
        let _ = std::fs::remove_file(&public);
        let out = Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-C", "k8slab", "-f"])
            .arg(key)
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => NO_OPENSSH.to_string(),
                _ => format!("failed to run ssh-keygen: {e}"),
            })?;
        if !out.status.success() {
            return Err(format!(
                "ssh-keygen failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(key, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("failed to set permissions on {}: {e}", key.display()))?;
    }
    std::fs::read_to_string(&public)
        .map(|s| s.trim().to_string())
        .map_err(|e| format!("failed to read {}: {e}", public.display()))
}

/// 공개 키를 vagrant 사용자의 `authorized_keys`에 넣는다. 이미 있으면 그대로 둔다
pub fn install_key(r: &mut dyn Remote, public: &str) -> Result<(), String> {
    if public.contains('\'') || public.contains('\n') {
        return Err(format!("Unexpected public key format: {public}"));
    }
    let q = format!("'{public}'");
    let cmd = format!(
        "mkdir -p ~/.ssh && chmod 700 ~/.ssh && touch ~/.ssh/authorized_keys && chmod 600 ~/.ssh/authorized_keys \
         && (grep -qxF {q} ~/.ssh/authorized_keys || echo {q} >> ~/.ssh/authorized_keys)"
    );
    let mut out = Vec::new();
    let code = guest::execute(r, false, &cmd, &mut |_, d| out.extend_from_slice(d))?;
    if code != 0 {
        return Err(format!(
            "failed to add the SSH key to the VM: {}",
            String::from_utf8_lossy(&out).trim()
        ));
    }
    Ok(())
}

/// 시스템 `ssh`의 인자. 베이그런트 `lib/vagrant/util/ssh.rb`, `ssh_run.rb`와 같다. `command`가 있으면 `-t`를 붙이고
/// `bash -l -c '<명령>'`으로 감싼다. `-t`는 로컬 표준 입력이 터미널일 때만 원격 터미널을 만든다
pub fn args(port: u16, key: &Path, command: Option<&str>) -> Vec<String> {
    let mut a: Vec<String> = [
        "-p",
        &port.to_string(),
        "-o",
        "LogLevel=FATAL",
        "-o",
        "Compression=yes",
        "-o",
        "IdentitiesOnly=yes",
        "-o",
        "StrictHostKeyChecking=no",
        "-o",
        "UserKnownHostsFile=/dev/null",
        "-i",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    a.push(key.to_string_lossy().into_owned());
    if command.is_some() {
        a.push("-t".into());
    }
    a.push("vagrant@127.0.0.1".into());
    if let Some(c) = command {
        a.push(format!("bash -l -c '{}'", c.replace('\'', r"'\''")));
    }
    a
}

/// 시스템 `ssh`를 실행하고 종료 코드를 돌려준다. 표준 입력, 출력, 오류는 그대로 넘긴다
pub fn run(port: u16, key: &Path, command: Option<&str>) -> Result<i32, String> {
    let status = Command::new("ssh")
        .args(args(port, key, command))
        .status()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => NO_OPENSSH.to_string(),
            _ => format!("failed to run ssh: {e}"),
        })?;
    // 신호로 끝나면 종료 코드가 없다. ssh 자체의 오류와 같은 255로 둔다
    Ok(status.code().unwrap_or(255))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_the_same_command_line_as_vagrant() {
        let key = Path::new("/home/u/.k8slab/ssh/id_ed25519");
        let a = args(60010, key, Some("echo 'hi' && date"));
        assert_eq!(
            a.join(" "),
            "-p 60010 -o LogLevel=FATAL -o Compression=yes -o IdentitiesOnly=yes -o StrictHostKeyChecking=no \
             -o UserKnownHostsFile=/dev/null -i /home/u/.k8slab/ssh/id_ed25519 -t vagrant@127.0.0.1 \
             bash -l -c 'echo '\\''hi'\\'' && date'"
        );
        let a = args(2222, key, None);
        assert_eq!(a.last().unwrap(), "vagrant@127.0.0.1");
        assert!(!a.contains(&"-t".to_string()));
    }

    #[test]
    fn makes_one_key_even_when_called_together() {
        if Command::new("ssh-keygen").arg("-?").output().is_err() {
            eprintln!("ssh-keygen이 없어 건너뜁니다");
            return;
        }
        let dir = std::env::temp_dir().join(format!("k8slab-keytest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let key = dir.join("id_ed25519");
        let keys: Vec<String> = (0..4)
            .map(|_| {
                let key = key.clone();
                std::thread::spawn(move || ensure_key(&key).unwrap())
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect();
        assert!(keys
            .iter()
            .all(|k| k == &keys[0] && k.starts_with("ssh-ed25519 ")));
        // 공개 키만 없어지면(만드는 도중 중단) 다시 만든다. 권한이 넓어지면 0600으로 되돌린다
        std::fs::remove_file(key.with_extension("pub")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o644)).unwrap();
        }
        let again = ensure_key(&key).unwrap();
        assert_ne!(again, keys[0]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o644)).unwrap();
            ensure_key(&key).unwrap();
            let mode = std::fs::metadata(&key).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
