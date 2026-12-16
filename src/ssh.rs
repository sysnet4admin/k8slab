//! 내장 SSH: 로그인 대기, 명령 실행([`Session`]). box가 허용하는 비밀번호(vagrant/vagrant)로 로그인하고 호스트 키는 확인하지 않는다(실습 VM이라서).
//! `russh`는 비동기 라이브러리라 이 파일 안에서만 단일 스레드 tokio 런타임을 사용한다.

use crate::guest::{Remote, Stream};
use russh::client;
use russh::keys::PublicKeyOrCertificate;
use russh::ChannelMsg;
use std::sync::Arc;
use std::time::{Duration, Instant};

const USER: &str = "vagrant";
const PASSWORD: &str = "vagrant";

/// 응답 없는 keepalive를 몇 번까지 기다리는지(15초마다, 약 2분)
pub const KEEPALIVE_MAX: usize = 8;

/// Windows 하이퍼바이저가 켜져 있을 때(약 15분). VirtualBox가 Hyper-V를 거쳐 VM을 실행하면 CPU가 여러 개인 VM이 바쁠 때
/// 게스트가 몇 분씩 멈췄다가 다시 돈다(VirtualBox 7.2.8에서 약 4분, 9분을 보았다). 그동안 sshd가 응답하지 못해도 연결을
/// 끊지 않고 기다린다. 끊으면 프로비저닝 스크립트가 중간에 멈춘 채 남는다
pub const KEEPALIVE_MAX_HYPERVISOR: usize = 60;

struct Accept;

impl client::Handler for Accept {
    type Error = russh::Error;

    async fn check_server_key(&mut self, _: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        Ok(true)
    }
}

fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("Could not create the SSH runtime: {e}"))
}

/// 로그인 1번의 결과
enum Login {
    Ok,
    /// 비밀번호가 거부됐다(다른 VM이나 프로그램일 수 있다)
    Rejected,
    /// 아직 접속되지 않는다(부팅 중)
    NotYet(String),
}

/// 1번 로그인해 본다
async fn try_login(port: u16) -> Login {
    let config = Arc::new(client::Config {
        inactivity_timeout: Some(Duration::from_secs(10)),
        ..Default::default()
    });
    let connect = client::connect(config, ("127.0.0.1", port), Accept);
    let mut session = match tokio::time::timeout(Duration::from_secs(10), connect).await {
        Err(_) => return Login::NotYet("connection timed out".into()),
        Ok(Err(e)) => return Login::NotYet(e.to_string()),
        Ok(Ok(s)) => s,
    };
    let auth = session.authenticate_password(USER, PASSWORD).await;
    let _ = session
        .disconnect(russh::Disconnect::ByApplication, "", "en")
        .await;
    match auth {
        Ok(a) if a.success() => Login::Ok,
        Ok(_) => Login::Rejected,
        Err(e) => Login::NotYet(e.to_string()),
    }
}

/// 로그인한 SSH 연결. 명령마다 채널을 연다
pub struct Session {
    rt: tokio::runtime::Runtime,
    handle: client::Handle<Accept>,
}

impl Session {
    /// `127.0.0.1:port`에 vagrant 비밀번호로 로그인한다. 프로비저닝은 몇 분 동안 출력이 없을 수 있어 시간 제한 대신
    /// keepalive로 연결이 살아 있는지 본다(15초마다 보내고 `keepalive_max`번 응답이 없으면 끊는다. [`KEEPALIVE_MAX`],
    /// [`KEEPALIVE_MAX_HYPERVISOR`])
    pub fn connect(port: u16, keepalive_max: usize) -> Result<Session, String> {
        let rt = runtime()?;
        let config = Arc::new(client::Config {
            keepalive_interval: Some(Duration::from_secs(15)),
            keepalive_max,
            ..Default::default()
        });
        let handle = rt.block_on(async {
            let connect = client::connect(config, ("127.0.0.1", port), Accept);
            let mut h = tokio::time::timeout(Duration::from_secs(30), connect)
                .await
                .map_err(|_| format!("SSH connection to 127.0.0.1:{port} timed out"))?
                .map_err(|e| format!("SSH connection to 127.0.0.1:{port} failed: {e}"))?;
            let auth = h
                .authenticate_password(USER, PASSWORD)
                .await
                .map_err(|e| format!("SSH login to 127.0.0.1:{port} failed: {e}"))?;
            if !auth.success() {
                return Err(format!(
                    "Password login as vagrant was rejected at 127.0.0.1:{port}."
                ));
            }
            Ok::<_, String>(h)
        })?;
        Ok(Session { rt, handle })
    }
}

/// 종료 코드를 받은 뒤 서버가 채널을 닫기를 기다리는 시간. 그동안 남은 출력을 받는다
const AFTER_EXIT: Duration = Duration::from_secs(1);

impl Remote for Session {
    /// 표준 입력을 보내는 동안에도 출력을 읽는다. 원격 명령이 입력을 다 읽기 전에 끝나면 창(window)이 다시 열리지 않아
    /// 보내기가 멈추기 때문이다.
    ///
    /// sshd는 종료 코드를 남은 출력보다 먼저 보낼 수 있으므로 종료 코드를 받은 뒤에도 서버가 채널을 닫을 때까지 출력을
    /// 읽는다. 명령이 백그라운드로 띄운 작업(`(sleep 540 && kubectl apply ...)&`)이 출력을 잡고 있으면 서버가 닫지 않는다.
    /// 그때는 [`AFTER_EXIT`]가 지나면 베이그런트처럼 채널을 닫고 돌아간다(`communicators/ssh/communicator.rb`의
    /// exit-status 처리. 베이그런트는 바로 닫는다). 띄운 작업은 게스트에서 계속 실행된다
    fn exec(
        &mut self,
        command: &str,
        stdin: &[u8],
        out: &mut dyn FnMut(Stream, &[u8]),
    ) -> Result<u32, String> {
        let handle = &self.handle;
        let fail = |e: russh::Error| format!("failed to run the command over SSH ({command}): {e}");
        self.rt.block_on(async {
            let ch = handle.channel_open_session().await.map_err(fail)?;
            ch.exec(true, command).await.map_err(fail)?;
            let (mut rd, wr) = ch.split();
            let writing = async {
                if !stdin.is_empty() {
                    wr.data(stdin).await?;
                }
                wr.eof().await
            };
            tokio::pin!(writing);
            let mut writing_done = false;
            let mut code: Option<u32> = None;
            let give_up = tokio::time::sleep(Duration::MAX);
            tokio::pin!(give_up);
            loop {
                let msg = tokio::select! {
                    // 보내기가 실패하면(원격이 먼저 끝남) 그만 보내고 종료 코드를 기다린다
                    _ = &mut writing, if !writing_done => {
                        writing_done = true;
                        continue;
                    }
                    msg = rd.wait() => msg,
                    // russh는 먼저 닫은 채널을 지우므로 닫은 뒤에는 서버의 Close를 기다리지 않고 돌아간다
                    _ = &mut give_up, if code.is_some() => {
                        let _ = wr.close().await;
                        break;
                    }
                };
                match msg {
                    None | Some(ChannelMsg::Close) => break,
                    Some(ChannelMsg::Data { data }) => out(Stream::Out, &data),
                    Some(ChannelMsg::ExtendedData { data, ext: 1 }) => out(Stream::Err, &data),
                    Some(ChannelMsg::ExitStatus { exit_status }) => {
                        code = Some(exit_status);
                        writing_done = true;
                        give_up
                            .as_mut()
                            .reset(tokio::time::Instant::now() + AFTER_EXIT);
                    }
                    Some(ChannelMsg::ExitSignal { signal_name, .. }) => {
                        return Err(format!(
                            "Command was terminated by signal {signal_name:?}: {command}"
                        ))
                    }
                    Some(ChannelMsg::Failure) => {
                        return Err(format!("The guest refused to run the command: {command}"))
                    }
                    Some(_) => {}
                }
            }
            code.ok_or_else(|| {
                format!("Did not receive an exit code (the connection may have dropped): {command}")
            })
        })
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.rt.block_on(self.handle.disconnect(
            russh::Disconnect::ByApplication,
            "",
            "en",
        ));
    }
}

/// `127.0.0.1:port`로 로그인될 때까지 기다린다. `alive`가 거짓이면(VM이 꺼짐) 바로 멈추고
/// 비밀번호가 3번 연달아 거부되면 멈춘다. `limit`이 지나면 마지막 오류를 알린다
pub fn wait_login(port: u16, limit: Duration, alive: &dyn Fn() -> bool) -> Result<(), String> {
    let rt = runtime()?;
    let start = Instant::now();
    let mut rejected = 0;
    loop {
        if !alive() {
            return Err(format!(
                "The VM stopped while waiting for SSH (127.0.0.1:{port}). Check the VM state in VirtualBox."
            ));
        }
        let last = match rt.block_on(try_login(port)) {
            Login::Ok => return Ok(()),
            Login::Rejected => {
                rejected += 1;
                if rejected >= 3 {
                    return Err(format!(
                        "Password login as vagrant was rejected 3 times at 127.0.0.1:{port}. Another VM or program may be using this port."
                    ));
                }
                "password rejected".to_string()
            }
            Login::NotYet(e) => {
                rejected = 0;
                e
            }
        };
        if start.elapsed() >= limit {
            return Err(format!(
                "Could not log in over SSH (127.0.0.1:{port}) within {}: {last}",
                crate::progress::human(limit)
            ));
        }
        // 부팅이 끝나는 순간을 늦게 알아채지 않게 1초마다 다시 시도한다(3초이면 노드마다 평균 1.5초를 더 기다린다)
        std::thread::sleep(Duration::from_secs(1));
    }
}
