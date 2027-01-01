# halt, destroy, status, ssh, snapshot 설계

`up` 다음에 만드는 명령이다. 기준은 베이그런트 2.4.9 소스의 동작이다. 괄호 안의 경로는
베이그런트 소스 안의 파일이다. 모든 명령은 현재 폴더의 k8slabfile(없으면 Vagrantfile)과 `.k8slab/state.json`을 읽는다. 이름을 주면 그 노드만,
주지 않으면 모든 노드가 대상이다.

## 사용하는 곳

- 쿠버네티스 시험 클러스터를 다루는 자동화 스크립트:
  - `ssh <VM> -c "<명령>"`. 종료 코드로 성공을 판단하고 `bash -s` 아래에 파일을 표준 입력으로 넘긴다(`< metallb.sh`).
    출력에서 `\r`을 지운다(`tr -d '\r'`). 베이그런트가 `-t`로 터미널을 요청해 출력이 CRLF가 될 때가 있기 때문이다.
  - `status`는 `awk '/running/{print $1}'`, `awk '/cp-k8s.*running/{print $1; exit}'`로 읽는다.
  - `halt`, `halt <VM> <VM>`, `destroy -f`, `snapshot save <이름> [--force]`, `snapshot restore <이름> [--no-provision]`, `snapshot list`.
- 강의(각 강의의 ch2/2.3 Manual-Setup README): `vagrant upload <파일> /home/vagrant/<파일> <VM>`, `vagrant ssh <VM>`(대화형).
  `upload`는 다른 곳에서 사용하지 않는다.
- 강의와 책의 나머지 실습은 `up`과 `destroy -f`를 사용하고 VM에는 SSH 클라이언트(Tabby 등)로 `127.0.0.1:<포트>`에 접속한다.

## 공통

- 대상 순서: `halt`, `destroy`는 적힌 순서의 반대로 한다(`with_target_vms(argv, reverse: true)`). 워커를 먼저 내리고 컨트롤
  플레인을 마지막에 내린다. `snapshot save`도 반대로 한다(베이그런트와 다르다. 이유는 아래 "snapshot"). `status`, `snapshot restore`,
  `snapshot list`, `ssh`는 적힌 순서다.
- VM을 찾는 방법은 `up`과 같다(`.k8slab/state.json`의 UUID). 기록이 없거나 VirtualBox에 VM이 없으면 "not created"다.
- 없는 이름을 주면 멈추고 있는 노드를 알린다. `ssh`는 대상이 1대여야 하고 노드가 여러 대인데 이름이 없으면 멈춘다
  (베이그런트 `single_target`).

## status (`plugins/commands/status/command.rb`)

```
Current machine states:

cp-k8s-1.35.0             running (virtualbox)
w1-k8s-1.35.0             not created (virtualbox)

<안내 문구>
```

- 이름은 25칸(더 긴 이름이 있으면 그 길이)에 맞춰 왼쪽 정렬한다. 상태는 VirtualBox의 `VMState` 값을 그대로 적는다(베이그런트의
  짧은 설명과 같다): running, poweroff, saved, paused, aborted, aborted-saved, gurumeditation 등. 기록이 없으면 not created, VM
  파일에 접근하지 못하면(`showvminfo`에 `name="<inaccessible>"`만 나옴) inaccessible이다(`driver/version_5_0.rb`의 `read_state`).
  어느 VM이 이상해도 나머지 VM은 그대로 보여 준다.
- 첫 줄과 `(virtualbox)`도 베이그런트와 같게 둔다. 자동화 스크립트가 줄 단위로 읽기 때문이다. 마지막 안내 문구만 한국어로 적는다.

## halt (`plugins/providers/virtualbox/action.rb`의 `action_halt`, `guests/linux/cap/halt.rb`)

- 실행 중: SSH로 `sudo systemctl poweroff`를 보내고 60초(`graceful_halt_timeout`)까지 꺼지기를 기다린다. 그래도 켜져 있으면
  `controlvm poweroff`. `-f`이면 바로 `controlvm poweroff`. SSH로 접속하지 못하면 기다리지 않고 바로 전원을 끊는다(베이그런트
  GracefulHalt는 게스트가 준비되지 않으면 기다리지 않는다). 기다리는 동안 VM이 꺼지는 도중이면 `showvminfo`가 잠깐 "The object is
  not ready"(E_ACCESSDENIED)로 실패한다. 이때는 멈추지 않고 다시 묻는다(베이그런트 `read_state`도 `retryable: true`로 다시
  묻는다). 기다리는 시간이 끝날 때까지 실패하면 그 오류로 멈춘다.
- 끄기 직전에 게스트의 systemd가 서비스와 컨테이너를 기다리는 시간을 30초로 줄인다(베이그런트와 다르다). 기본값은 1분 30초라서, 종료 신호를
  받고도 끝나지 않는 컨테이너가 있으면 60초가 먼저 지나 전원을 끊게 된다. 두 가지를 확인했다. 하나는 종료 신호를 처리하지 않는
  컨테이너(`sleep`만 실행하는 파드 등)다. 다른 하나는 kube-apiserver다. 10초 안에 끝날 때도 있지만 신호를 받고 60초 뒤에 끝나기도 하고, etcd가
  먼저 꺼지면 75초 뒤에도 실행 중이었다. kube-apiserver의 데이터는 etcd에 있으므로 30초에 끝내도 잃는 것이 없다. 30초는 쿠버네티스가 파드를
  지울 때 기다리는 기본 시간(`terminationGracePeriodSeconds`)과 같다. `/run/systemd/system.conf.d/k8slab.conf`에 적고 `systemctl daemon-reload`를 실행하면 이미 실행 중인
  컨테이너에도 적용되고, `/run`은 메모리에 있어 다음 부팅에는 남지 않는다. 실습 파일을 바꾸지 않으므로 모든 실습과 이미 만든 VM에 적용된다.
- 이때 `kubepods.slice`의 `Conflicts=shutdown.target`과 `Before=shutdown.target`도 함께 적는다. kubelet이 만든 이 slice에는 원래 이 설정이 있어 파드가
  다른 서비스와 함께 종료 신호를 받는데, `daemon-reload`를 하면 사라진다(systemd 255). 그대로 두면 파드가 서비스와 마운트가 모두 정리된 뒤 맨 끝에
  신호를 받는다. 시간만 줄이고 끄는 순서는 바꾸지 않는다.
- 저장됨: `discardstate`로 저장 상태를 버린다. 일시 정지: 풀고 위와 같이 종료한다. gurumeditation: 바로 전원을 끊는다(ForcedHalt는
  running과 gurumeditation일 때만 끊는다). 꺼짐, aborted, aborted-saved 등: 아무것도 하지 않는다.
- inaccessible인 VM은 알리고 건너뛴 뒤 나머지 VM을 계속 처리한다(베이그런트는 그 VM에서 멈춘다).
- `controlvm poweroff`가 실패하면 상태를 다시 본다. 꺼졌거나 aborted이면(정상 종료가 끝난 직후였거나 끄는 도중 VM 프로세스가 죽음) 성공으로
  보고 계속한다. 아직 켜져 있으면 그 오류로 멈춘다.
- `-f`와 `destroy -f`: VM 프로세스가 응답하지 않으면 `showvminfo`와 `controlvm poweroff`가 끝나지 않는다. 그래서 다른 조회보다 먼저 VM마다
  응답하는지 60초까지 보고, 전원을 끊을 때도 60초까지 기다린다. 넘으면 그 VM의 VBoxHeadless 프로세스를 UUID로 찾아 끝낸다. `-f`가 없는
  `halt`, `destroy`와 `status`는 제한 시간 없이 기다린다.
- VM 프로세스를 끝낸 뒤에는 꺼진 것(aborted)을 확인할 때까지 다시 묻는다. 끝낸 직후의 조회는 잠깐 실패할 수 있다. 1분쯤 지나도 VirtualBox가
  답하지 않으면 VBoxSVC를 끝내거나 다시 시작하라고 알리고 멈춘다. VBoxSVC를 끝내면 실행 중인 다른 VM도 꺼지므로 k8slab이 직접 끝내지 않는다.
- Windows에서는 VM 1대가 VBoxHeadless 프로세스 3개다. VM인 마지막 프로세스(`suplib-3rdchild`)만 끝낸다. 나머지는 스스로 끝난다. 3개를 앞에서부터
  모두 끝내면 VM 프로세스가 끝나다 말고 남아 VBoxSVC가 답하지 않는 일이 잦다.

## destroy (`action_destroy`, `plugins/commands/destroy/command.rb`)

- `-f`가 없으면 VM마다 묻는다: `<노드>: Delete this VM? [y/N]`. 표준 입력이 터미널이 아니면 묻지 않고 멈춘다(베이그런트도 오류).
  모두 거절하면 1, 일부만 거절하면 2로 끝난다(베이그런트와 같다).
- 위 `halt`의 `-f`와 같이 종료한다(베이그런트 기본값 `force_halt: true`). 그다음 `unregistervm --delete`, 상태에서 그 노드를 지운다.
  inaccessible인 VM은 지우지 않고 건너뛴다.
- `-f`이면 대상 VM을 모두 끈 뒤에 하나씩 지운다. 베이그런트는 VM마다 끄고 지운다. VM을 하나 지우면 VirtualBox 관리자 창의 선택이 다음 VM으로
  옮겨 가 그 VM의 정보를 읽는데, 그 순간 그 VM을 끄고 지우면 관리자 창에 "가상 머신의 세션을 열 수 없습니다" 오류가 뜬다. 관리자 창을 열고
  VM 4대를 지우는 것을 31번씩 비교하니 VM마다 끄고 지울 때는 16번, 모두 끈 뒤 지울 때는 0번 떴다. 끄지 못한 VM이 있으면 아무것도 지우지 않고
  멈춘다. `-f`가 없으면 VM마다 묻기 때문에 묻고 끄고 지우는 순서를 그대로 둔다.
- Windows에서는 전원을 끊은 직후 VM 프로세스가 끝나면서 `Logs\VBoxHardening.log`를 늦게 써서 `--delete`가 이 파일과 VM 폴더를
  남길 수 있다. 폴더가 남으면 같은 이름의 VM을 다시 만들 때 VirtualBox가 VM 폴더 이름을 바꾸지 못한다. 그래서 지우기 전에
  `CfgFile`로 VM 폴더를 알아 두고, 지운 뒤 그 폴더에 `Logs` 폴더만 남아 있으면 5초까지 다시 해 보며 지운다. 다른 파일이 있으면
  건드리지 않는다. 베이그런트에는 없는 처리다(베이그런트는 같은 순서로 지워도 이 파일을 남기지 않았다).
- 지우기 전에 VM 폴더의 `Snapshots`에서 어디에도 연결되지 않은 디스크를 먼저 지운다(`closemedium --delete`, 0.3.7). 실행 중 저장이 실패한 VM을
  끄지 않고 다시 저장하면 이런 디스크가 생긴다(아래 "snapshot"). 남아 있으면 VirtualBox가 그 부모 디스크를 지우지 못해 `--delete`가
  `VBOX_E_OBJECT_IN_USE`로 끝난다. VM은 목록에서만 빠지고 파일이 남아 다음 `up`도 `already exists`로 실패한다. 스냅샷에 연결된 디스크도 후보에
  들어가지만 VirtualBox가 거절하므로 그대로 남는다.
- 기본 VM(`/k8slab-base`)과 box, 호스트 전용 네트워크는 지우지 않는다(아래 "정한 것" 3).

## ssh (`plugins/commands/ssh/command.rb`, `lib/vagrant/action/builtin/ssh_run.rb`, `lib/vagrant/util/ssh.rb`)

베이그런트는 2가지 경우 모두 시스템의 `ssh` 클라이언트를 실행한다.

- `ssh <VM>`: 대화형 셸.
- `ssh <VM> -c "<명령>"`: `ssh -t ... vagrant@127.0.0.1 "bash -l -c '<명령>'"`. 명령 안의 `'`는 `'\''`로 바꾼다. `-t`는 로컬 표준 입력이
  터미널일 때만 원격 터미널을 만든다(OpenSSH). 그때는 표준 오류가 표준 출력에 섞이고 줄 끝이 CRLF다. 표준 입력은 원격 명령으로
  넘어가고 원격 명령의 종료 코드가 그대로 k8slab의 종료 코드가 된다.
- 옵션은 베이그런트와 같다: `-p <포트> -o LogLevel=FATAL -o Compression=yes -o IdentitiesOnly=yes -o StrictHostKeyChecking=no
  -o UserKnownHostsFile=/dev/null -i <키>`. Windows의 OpenSSH도 `/dev/null`을 받는다.
- k8slab 자신의 오류(없는 이름, VM이 없거나 실행 중이 아님, 키를 넣지 못함)는 1로 끝난다(베이그런트와 같다). 255는 ssh의 오류다.
  `ssh -c`는 원격 명령의 출력 말고는 표준 출력에 아무것도 출력하지 않는다(자동화 스크립트가 출력을 그대로 읽는다).
- 키(`~/.k8slab/ssh/id_ed25519`): 자동화 스크립트가 `ssh -c`를 동시에 실행해도 1번만 만들도록 `id_ed25519.lock`을 잠근다. 개인 키와 공개 키 중
  하나라도 없으면 둘 다 다시 만든다. `ssh-keygen`의 입출력은 터미널에 연결하지 않는다. macOS에서는 베이그런트처럼 접속할 때마다 개인
  키 권한을 0600으로 맞춘다(권한이 넓으면 ssh가 키를 사용하지 않고 비밀번호를 묻는다).

## snapshot (`plugins/commands/snapshot/command/{save,restore,list}.rb`, `driver/version_5_0.rb`)

- `snapshot save [VM] <이름> [-f]`: VM이 없으면 알리고 넘어간다. 같은 이름이 있으면 `-f`일 때 지우고 다시 만들고 아니면 멈춘다.
  `snapshot <UUID> take <이름>`(실행 중이면 메모리 상태도 들어간다). 저장할 수 없는 VM이 있으면 다른 VM의 스냅샷을 만들거나 지우기 전에 멈춘다.
  - 컨트롤 플레인을 마지막에 저장한다(0.3.8). VM을 1대씩 저장하므로 저장한 때가 서로 다르다(Windows PC에서 VM 3대에 40초쯤). 컨트롤 플레인을 먼저
    저장하면 그 뒤에 워커가 API 서버에 기록한 것이 되돌린 컨트롤 플레인에 없다. 워커는 이미 기록했다고 알고 있어 다시 보내지 않는다. 그래서 기록이
    사라지고, 워커가 몇 분 동안 NotReady이거나 배포가 끝나지 않는 상태로 남을 수 있었다. 반대로 저장하면 컨트롤 플레인에만 있고 워커가 모르는 것이
    남는데, 이것은 워커가 다시 받는다.
  - 실행 중인 VM은 드물게 저장에 실패한다(`VERR_VD_VMDK_INVALID_HEADER`). VirtualBox는 VM을 멈추기 전에 새 디스크부터 만드는데
    (`SnapshotImpl.cpp`), 이때 VM이 사용 중인 디스크 파일을 다른 프로세스가 열어 블록 표와 그 사본이 같은지 검사한다(`VMDK.cpp`). VM은 둘을 차례로
    기록하므로 그 사이에 열면 깨진 파일로 본다. 그래서 저장하기 직전에 게스트에서 `sync`를 실행해 겹칠 가능성을 줄인다(0.3.7).
    워커가 이미지를 받는 동안 디스크에 새 블록을 기록하는 횟수가 초당 26회에서 `sync` 직후 10회로 줄었다. 없어지지는 않는다.
  - 실패하면 다시 하지 않는다. VirtualBox는 새 디스크를 만들지 못하면 그 VM의 디스크 연결이 없는 것으로 안다. 연결 목록을 비우고 시작하는데
    (`Machine::i_createImplicitDiffs`), 되돌릴 때는 새로 만든 디스크가 없으면 바로 끝난다(`i_deleteImplicitDiffs`). 7.2.24에도 같은 코드가 있다.
    - VM은 그대로 실행된다. VM을 종료하면 연결이 돌아오고 실패한 뒤에 기록한 내용도 남는다.
    - 종료하기 전에 다시 저장하면 성공했다고 나오지만 디스크가 없는 스냅샷이 된다(되돌리면 `VERR_SSM_LOAD_CONFIG_MISMATCH`). 이때부터는 VM을
      종료해도 연결이 돌아오지 않는다. `savestate`도 같다.
    - 그래서 k8slab은 종료한 뒤에 저장하라고 알린다. 실행 중인데 디스크 연결이 없는 VM은 저장하지 않는다.
    - 꺼진 VM에 디스크가 없으면(0.3.6까지의 버전이나 VirtualBox 관리자에서 다시 저장한 VM) `up`과 `snapshot save`가 바로 멈춘다. 이전
      스냅샷으로 되돌리거나 실습을 새로 만들라고 알린다. 이전 스냅샷에는 디스크가 있으므로 되돌리면 다시 사용할 수 있다.
  - VM을 먼저 멈추고(`controlvm pause`) 저장하면 실패하지 않지만 사용하지 않는다. VirtualBox는 저장하려고 스스로 멈춘 VM을 다시 실행할 때만 USB 장치를
    다시 연결한다(`DrvVUSBRootHub.cpp`의 `vusbRhResume`). 밖에서 멈추고 `resume`하면 연결되지 않은 상태로 남아 다음 저장에서 VM 프로세스가 비정상
    종료된다(7.2.8, arm64에서 VM 3대 모두).
- `snapshot restore [VM] <이름> [--no-provision] [--no-start]`: 그 이름의 스냅샷이 없는 VM이 있으면 다른 VM을 종료하기 전에 멈춘다(0.3.8). VM 이름을
  주지 않았으면 아직 만들지 않은 VM은 건너뛴다. 그다음 `halt -f`와 같이 종료하고(저장 상태를 버리고
  gurumeditation도 전원을 끊는다) `snapshot <UUID> restore <이름>`. `--no-start`가 아니면 모든 VM을 되돌린 뒤 `up` 1번으로 시작한다(베이그런트는 VM마다 되돌리고 시작한다). 노드마다 `up`을 부르면 Windows 하이퍼바이저 확인(`docs/up.md`)을 노드마다 묻기 때문이다. 실행 중에 만든 스냅샷은 저장됨 상태로 돌아오므로 다시 시작만 한다(`docs/up.md`의 "저장된 상태에서 시작하기").
  프로비저닝은 `up`처럼 아직 하지 않은 노드만 한다(상태 파일은 스냅샷에 포함되지 않는다. 베이그런트의 sentinel도 같다).
- `snapshot list [VM]`: VM마다 `==> <노드>:` 다음 줄부터 스냅샷 이름(이름순). 없으면 `No snapshots have been taken yet!`과 같은 뜻의
  한국어 문구.
- `delete`, `push`, `pop`은 사용하는 곳이 없어 두지 않는다.

## 정한 것 (2026-12-02)

| # | 질문 | 정한 것 | 이유 |
|---|---|---|---|
| 1 | `ssh`를 무엇으로 할까 | 시스템 `ssh` 클라이언트를 실행한다(베이그런트와 같다) | 대화형 셸의 터미널 처리(원시 모드, 창 크기, Ctrl-C)와 `-t`의 동작(CRLF, 표준 입력 전달, 종료 코드)이 베이그런트와 같아진다. macOS와 Windows 10 이상에는 OpenSSH 클라이언트가 들어 있다. 내장 SSH(russh)로 만들면 이 터미널 처리를 Windows와 macOS 각각 직접 만들어야 한다 |
| 2 | 시스템 `ssh`가 사용할 인증 | k8slab이 키를 1번 만들고(`~/.k8slab/ssh/`, `ssh-keygen`) `ssh`가 접속하기 전에 box의 비밀번호로 로그인해 VM의 `authorized_keys`에 넣는다. 사용자가 입력하는 것은 없다 | 다른 안은 box에 이미 들어 있는 베이그런트의 공개된 키다. 준비가 필요 없지만 그 키 파일을 k8slab이 배포해야 하고 베이그런트 2.4.0부터 2.4.9까지는 BUSL(경쟁 용도를 제한하는 비오픈소스 라이선스)이다(main 브랜치는 2026-11-02에 MIT로 돌아왔다). 비밀번호 로그인이 이미 열려 있어 보안은 어느 안이든 같다 |
| 3 | `destroy` 뒤 사용하지 않는 호스트 전용 네트워크 | 지우지 않는다. 네트워크를 관리하는 명령도 두지 않고 확인하고 지우는 방법을 README에 적는다 | 대역이 같은 네트워크를 다시 사용해 대역마다 1개를 넘지 않는다. macOS에서는 VM이 실행 중일 때만 호스트 인터페이스로 보인다. Windows에서 지우면 다음 `up`마다 관리자 권한(UAC) 창이 뜬다. 베이그런트에도 네트워크 명령이 없고 VirtualBox 네트워크 관리자와 VBoxManage로 지울 수 있다. 필요해지면 그때 더한다 |
| 4 | `upload`를 만들까 | 만들지 않는다 | 각 강의의 Manual-Setup README만 사용한다. 파일은 `scp`, Tabby의 SFTP, macOS에서는 `ssh -c "cat > <경로>" < <파일>`로도 올릴 수 있다(Windows PowerShell은 `<`를 받지 않는다) |

## 시험

- 가짜 `VBoxManage`로: 대상 순서, 상태별 halt와 destroy 처리, snapshot 이름 충돌과 `-f`, restore 뒤 시작, status 출력 형식
  (위 "사용하는 곳"의 `awk` 패턴을 그대로 적용해 본다).
- `ssh -c`가 만드는 `ssh` 명령줄(따옴표, 옵션), 종료 코드 전달.
- CI의 sshd 시험에 시스템 `ssh` 클라이언트로 `-c`를 실행하는 시험을 더한다(표준 입력 전달, 종료 코드).
- 실제 VM으로: 위 "사용하는 곳"의 명령을 차례로 실행한다.
