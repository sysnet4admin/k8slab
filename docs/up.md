# `k8slab up` 설계 (2026-12-01)

`up`은 실습 폴더의 설정을 읽어 VirtualBox에 VM을 만들어 부팅하고 처음 1번 프로비저닝한다. 수강생이 영상의 `vagrant up`을
`k8slab up`으로 바꿔 실행했을 때 같은 결과(VM 이름, VirtualBox 그룹, IP, SSH 포트, 프로비저닝 순서와 방식)가 나와야 한다.
VirtualBox 동작은 `tools/reference/k8s-lab.sh`(macOS에서 VM 4대, 고정 IP, MetalLB, 재시작까지 확인한 셸 시제품)를 따르고
베이그런트와 다르게 동작할 수 있는 곳은 베이그런트 소스를 기준으로 맞춘다. 근거로 삼은 베이그런트 소스 경로를 항목마다 적었다.

## 범위

- 명령: `k8slab up [이름...]`. 이름을 주면 그 노드만 올린다(자동화 스크립트가 `vagrant up w3-k8s-1.36.2`처럼 사용한다).
- 옵션은 `--no-provision` 1개다(프로비저닝만 하지 않는다). 자동화 스크립트가 `vagrant up --no-provision`과 `vagrant up 이름1 이름2`를
  사용한다. 강의는 옵션을 붙이지 않는다. 없는 이름을 주면 멈춘다. 베이그런트가 받는 `/정규식/` 이름은 사용하는 곳이 없어 두지 않는다.
- 호스트: Windows와 macOS(README의 지원 범위). Linux에서는 `up`을 지원하지 않는다(시험만 Linux CI에서 돌린다). Windows on ARM은
  지원하지 않는다(x86_64 실행 파일이 에뮬레이션으로 돌면 amd64 box를 선택한다).
- VirtualBox 7.1 이상. 강의가 안내하는 버전이 7.1.10이고 베이그런트의 7.1, 7.2 드라이버도 7.0과 차이가 없다.
- 만들지 않는 것: 공유 폴더, GUI 창. `halt`, `destroy`, `status`, `ssh`, `snapshot`은 `docs/commands.md`에 있다.
- 출력 문구는 베이그런트와 같지 않다. 같아야 하는 것은 만들어지는 VM과 프로비저닝 결과다.

## 흐름

노드는 적힌 순서대로 1대씩 끝까지 올린다(베이그런트와 같다). 워커의 `kubeadm join`은 컨트롤 플레인이 먼저 프로비저닝되어 있어야
하므로 순서가 중요하다.

다만 노드 차례가 되면 다음 노드의 VM을 미리 만들어 켜 둔다(0.2.1). 다음 노드의 부팅(노드마다 약 16초)이 지금 노드의 부팅 대기,
게스트 설정, 프로비저닝과 겹쳐 기다리는 시간이 줄고, 프로비저닝 순서와 결과는 그대로다. `halt` 뒤 `up`처럼 부팅만 할 때도 부팅이
2대씩 겹친다.

- 미리 켜는 것은 다음 노드 1대이고 새로 만들거나 꺼져 있는(poweroff, aborted) VM일 때만이다. 지금 노드의 SSH 포트를 정한 뒤에 켜므로
  포트는 적힌 순서대로 배정한다(베이그런트와 같다). 게스트 설정(호스트 이름, 고정 IP)은 그 노드 차례에 SSH가 되면 한다.
- Windows 하이퍼바이저가 켜져 있으면 미리 켜지 않는다. CPU가 바쁘면 VM이 멈추고(아래 "Windows 하이퍼바이저") CPU를 1개로 부팅해
  나중에 꽂는 흐름과도 겹친다.
- 지금 노드에서 오류로 멈추면(부팅 대기, 게스트 설정, 프로비저닝) 미리 켠 VM을 끈다. 다음 `up`이 부팅하며 설정한다. 베이그런트와
  달리 실패한 뒤에도 다음 노드의 VM이 남는다(꺼진 상태).
- 미리 켠 뒤 게스트 설정 전에 `up`이 멈추면(Ctrl-C 등) VM이 켜진 채 남는다. 상태(`.k8slab/state.json`)에 `early`로 표시해 두고
  다음 `up`이 실행 중인 그 VM을 설정부터 한다. 설정하면 표시를 지운다.

1. 설정 읽기: k8slabfile이 있으면 그것을, 없으면 Vagrantfile을 읽어 실행 모델(`lab::Lab`)로 만든다. 지금의 `validate`를 그대로 적용한다.
2. `VBoxManage` 준비
   - 찾기: Windows는 `VBOX_MSI_INSTALL_PATH`, 그다음 `C:\Program Files\Oracle\VirtualBox`. macOS는 `/usr/local/bin`. 그 밖에는 `PATH`
     (`driver/base.rb`).
   - 실행할 때 `LANG=C`로 영어 출력을 받는다. 잠금 오류는 잠시 뒤 다시 실행한다. `startvm`이 종료 코드 1이어도 출력에
     "successfully started"가 있으면 성공으로 본다(`driver/base.rb`, `driver/version_5_0.rb`).
   - 버전이 7.1보다 낮으면 멈추고 알린다.
   - `~/.k8slab/vbox`에서 실행한다. `VBoxManage`가 VirtualBox 서비스(VBoxSVC)를 시작하면 서비스는 실행한 폴더를 작업 폴더로 삼고
     VM을 끌 때마다(`halt`, `destroy`) 네트워크 장치 로그(`<시각>-VBoxHeadless-<PID>.log`)를 그 폴더에 남긴다. 지금 폴더에서
     실행하면 실습 폴더에 VM마다 1개씩 쌓였다(macOS, VirtualBox 7.2.8에서 확인. 베이그런트도 프로젝트 폴더에서 실행한다). 7일이
     지난 로그는 지운다. 서비스가 이미 다른 곳에서 시작돼 있으면 그 작업 폴더에 남는다.
3. 호스트 전용 네트워크: 노드가 사용하는 /24 대역마다 찾고 없으면 만든다.
   - macOS는 `hostonlynet`, Windows는 `hostonlyif`. 이름이 아니라 대역으로 찾는다(`action/network.rb`). Windows 어댑터 이름에는 공백이
     있으므로 줄 전체를 이름으로 읽는다.
   - 대역 충돌은 베이그런트와 같게 판단한다(`action/network.rb`, `driver/version_7_0.rb`의 `read_bridged_interfaces`). `list bridgedifs`의
     인터페이스 중 네트워크 주소가 실습 대역과 같고 상태가 Down이 아닌 것이 있으면 멈춘다. 매번 확인하되 macOS에서는 이미 있는 호스트
     전용 네트워크와 같은 대역의 인터페이스를 뺀다. 실습 VM이 실행 중이면 VirtualBox의 `bridge100`이 192.168.1.1로 보이기 때문이다.
   - macOS 망은 하한 `.1`, 상한 `.254`로 만든다. vmnet은 하한을 호스트 주소로(하한이 네트워크 주소이면 그다음 주소) 사용하고 그
     뒤부터 상한까지를 DHCP 범위로 사용한다. macOS 27.3은 이 범위가 비면 망을 띄우지 못하고 VirtualBox는 1분을 기다린 뒤
     `vmnet_start_interface returned 1001`로 VM을 켜지 못한다. 베이그런트(`driver/version_7_0.rb`)와 k8slab 0.2.2까지는 하한과
     상한을 모두 `.0`으로 만들었다. 이 값은 macOS 26.0과 26.5에서는 된다.
   - 이미 있는 macOS 망의 DHCP 범위가 비어 있으면 `.1`~`.254`로 넓힌다. 베이그런트도 넓힌 망을 그대로 다시 사용한다. 다만 그 망에
     연결된 VM이 실행 중이면 그대로 둔다. 빈 범위로도 망을 띄우는 macOS라는 뜻이고 같은 망에 범위가 다른 VM이 붙으면 vmnet이
     거절할 수 있기 때문이다. 게스트의 eth1은 게이트웨이 없는 고정 IP이고 DHCP를 사용하지 않으므로 DHCP 범위와 겹쳐도 영향이 없다.
   - Windows에서 어댑터를 만든 뒤 IP를 주지 못하면 그 어댑터를 지운다. 남겨 두면 다음 실행에서 찾지 못해 계속 쌓인다.
4. 노드마다 VM을 찾는다("노드 상태"). 다른 곳이 만든 같은 이름의 VM이 있으면 네트워크와 box를 건드리기 전에 멈춘다.
5. box와 기본 VM: 새로 만들 노드가 있을 때만 준비한다(베이그런트도 VM이 없을 때만 box를 찾는다). 그래서 box를 지워도 이미 만든 VM은
   부팅된다. box를 버전과 아키텍처마다 1번만 가져온다(`VBoxManage import`). 이름은 `Ubuntu-k8s-<버전>-<아키텍처>-base(k8slab)`, 그룹은
   `/k8slab-base`, 스냅샷 `base`를 만든다. 기본 VM은 부팅하거나 지우지 않는다. 스냅샷이 없으면 다시 만든다. 기본 VM은 VirtualBox
   관리자 창의 목록에서 숨긴다(VM의 extradata `GUI/HideFromManager`, 0.3.1). 직접 다룰 VM이 아닌데 목록에 보여 정리해 달라는 요청이
   있었다. 값이 이미 있으면 그대로 둔다. 화면 표시일 뿐이라 실패해도 계속한다. 이전 버전이 만든 기본 VM도 숨기도록 새로 만들 노드가 없을
   때도 `up`마다 본다(0.3.7).
   - 기본 VM의 등록이 없는데 그 폴더(VirtualBox의 VM 폴더 아래 `k8slab-base/<이름>`)가 남아 있으면 가져오기가 "already exists"로
     실패한다. 그래서 가져오기 전에 정리한다(`recover_base`, 0.3.1). 이 상태가 되는 경우는 3가지다. 실습 VM이 있을 때 기본 VM을
     지우면 VirtualBox는 디스크에 차이 디스크가 딸려 있어 디스크는 남기고 등록만 지운다(현재 상태 디스크는 지운다). 그 뒤 마지막
     실습 VM을 지우면 VirtualBox가 기본 디스크도 지우고 설정 파일만 남는다. 가져오다 중단해도 파일이 남는다.
   - 설정 파일과 디스크가 있으면 `registervm`으로 다시 등록한다. 지워진 현재 상태 디스크는 스냅샷 `base`로 되돌려 다시 만든다. 실습
     VM의 디스크는 스냅샷의 디스크에서 이어져 있어 영향이 없다. 실행 중인 VM이 읽고 있는 디스크는 `locked`로 나오며 정상으로 본다.
   - 그 밖에는 그 폴더의 디스크를 목록에서 빼고(`closemedium`) 폴더를 지운 뒤 가져온다. 다른 VM의 디스크가 그 폴더의 디스크에서
     이어져 있으면(`list hdds`의 Parent UUID) 지우지 않고 오류로 알린다.
6. 노드 VM 만들기: 복제 직전에 VM 이름과 UUID를 상태에 적고 `clonevm --snapshot base --options link`로 등록하지 않고 복제한다. 설정
   파일(`.vbox`)의 그룹을 실습의 그룹으로 바꾸고 숨김 값을 뺀 뒤 `registervm`으로 등록한다(0.3.2). NIC1 MAC을 box의 값으로
   맞춘다(`action/match_mac_address.rb`, 만들 때 1번). 복제가 실패하면 VM과 기록을 지운다.
   - 이렇게 하는 이유: 복제본은 기본 VM의 그룹과 extradata를 물려받는다. 바로 등록하면(`--register`) 실습 VM도 관리자 창에서
     숨겨지고(0.3.1의 문제), 열려 있는 관리자 창은 나중에 `modifyvm --groups`나 `setextradata`로 바꿔도 창을 다시 열 때까지
     등록할 때의 값으로 보여 준다. `clonevm --groups`는 오류 없이 무시된다. 기본 VM의 그룹을 잠깐 바꾸는 방법은 다른 VM이 그 디스크를
     사용하는 동안 폴더 이름을 바꾸지 못해 실패한다(Windows).
   - 설정 파일이 아는 모양이 아니거나 고친 파일을 VirtualBox가 받지 않으면 원래 파일로 등록하고 숨김 값을 지운다. VM 이름에
     VirtualBox가 파일 이름에서 바꿀 수 있는 글자가 있으면 처음부터 `--register`로 복제한다. 그룹은 부팅 전에 바꾼다(7). 이때는
     관리자 창을 다시 열어야 맞게 보인다.
   - 등록하기 전에 중단되면 파일만 남아 다시 복제할 수 없다. 설정 파일의 UUID가 기록한 것과 같고 `Logs` 폴더가 없을 때만(한 번도 켜지
     않았다) 지우고 다시 만든다.
   - 0.3.1이 만든 VM은 `up`이 숨김 값을 지우고 1번 알린다. VM이 실행 중이어도 된다.
7. 부팅(VM이 멈춰 있을 때). 베이그런트는 부팅할 때마다 아래를 다시 적용한다(`action.rb`의 `action_boot`). 그래서 k8slabfile의 CPU나
   메모리를 바꾸면 다음 부팅에 반영된다.
   - `modifyvm`: 그룹(설정 파일의 그룹이 바뀌었을 때), CPU, 메모리, NIC1 NAT, NIC2 호스트 전용
     네트워크, 케이블 연결, 소리 장치 끄기
   - 소리 장치(`--audio-enabled off`)는 베이그런트에 없는 처리다. amd64 box의 VM에는 켜져 있어 VBoxHeadless가 Windows의 소리 장치 모듈
     (`MMDevAPI.dll`)을 불러온다. Windows 10과 VirtualBox 7.2.8에서 VM을 끄다가 이 모듈에서 VBoxHeadless가 죽은 일이 2번 있었다. 이때
     Windows가 띄운 오류 창을 닫을 때까지 `controlvm poweroff`가 끝나지 않는다. 끄면 이 모듈을 불러오지 않는 것을 VM 로그로 확인했다
   - `--rtcuseutc on`, `--natdnsproxy1 on`: 베이그런트처럼 따로 실행하고 실패해도 넘어간다(`action/sane_defaults.rb`). VirtualBox 7.2
     도움말에 `--natdnsproxy` 옵션이 보이지 않아 한 명령에 묶으면 전체가 실패할 수 있다
   - NIC1의 포트 포워딩 규칙을 모두 지우고 SSH 규칙을 다시 적는다(아래 "SSH 포트"). amd64 box에는 `ssh`(2222) 규칙이 이미 들어 있어
     그대로 두면 같은 이름의 규칙을 더할 수 없다(amd64 box의 `box.ovf`, 베이그런트의 ClearForwardedPorts)
   - `startvm --type headless`, SSH로 로그인될 때까지 5분까지 기다린다. 기다리는 동안 VM이 꺼지면 바로 멈추고(베이그런트
     `WaitForCommunicator`), 비밀번호가 3번 연달아 거부되면 멈춘다(그 포트를 다른 VM이 사용하고 있을 수 있다)
   - 게스트 설정(`src/guest.rs`): 호스트 이름을 먼저, 고정 IP를 다음에 한다. `action_boot`에서 SetHostname이 Network보다 안쪽에
     있어 먼저 끝나기 때문이다. 이 box는 systemd, `hostnamectl`, systemd-networkd, netplan을 사용하므로 베이그런트가 확인해 선택하는
     경로 중 그 경로만 둔다. 실행 중, 저장됨, 일시 정지 상태의 VM에는 하지 않는다(베이그런트도 부팅할 때만 한다).
     - 호스트 이름(`lib/vagrant/util/guest_hosts.rb`, `guests/debian/cap/change_host_name.rb`): `hostname -f`가 이미 같으면 아무것도
       하지 않는다. 다르면 `/etc/hosts`에 `127.0.X.1 <이름> <이름>`을 비어 있는 첫 X에 더한다. 이 box에서는 `127.0.1.1 vagrant`가 남고
       `127.0.2.1`에 더해진다. 그다음 `/etc/hostname`, `/etc/mailname`을 적고 `hostnamectl set-hostname`,
       `systemctl restart systemd-networkd`를 실행한다. `/etc/hosts`를 다시 적지 않는 실습(2판 책 2.2.x, 콘솔 실습, A.029 kwok)에서는
       이 줄이 그대로 남는다.
     - 고정 IP(`guests/debian/cap/configure_networks.rb`): `/tmp/vagrant-network-entry-<시각>`에 올린 뒤 `/etc/netplan/50-vagrant.yaml`로
       옮기고 `chown root:root`, `chmod 0644`, `netplan apply`. 내용은 Ruby `to_yaml` 결과와 같다(`---`로 시작하고 `addresses` 아래에
       `- <IP>/24`). 넷마스크는 베이그런트 기본값 255.255.255.0이다. box가 NIC 이름을 `eth0`,
       `eth1`로 고정하므로(커널 옵션 `net.ifnames=0`) 베이그런트와 같은 파일을 그대로 사용한다.
8. 프로비저닝(아래 "프로비저닝"): 처음 1번만. 올릴 노드의 스크립트와 복사할 파일이 모두 있는지는 설정을 읽은 직후 VM을 건드리기 전에
   확인한다(베이그런트의 ConfigValidate). 도중에 파일이 없다는 것을 알면 상태가 "시작함"으로 남기 때문이다. 시작하기 전에 상태를
   "시작함"으로 적고 모두 끝나면 "마침"으로 적는다. 다음 `up`에서 "시작함"인 노드(스크립트가 실패했거나 Ctrl-C로 멈췄다)는 VM을
   지우고 새로 만들어 처음부터 프로비저닝한다(0.2.2부터). 그전에는 베이그런트의 sentinel 파일처럼 다시 하지 않았는데, 그러면
   `kubeadm init`이 끊긴 컨트롤 플레인을 그대로 두고 워커의 `kubeadm join`이 5분 뒤 실패했다(2026-12-20 Windows PC). 어디까지
   했는지 알 수 없고 실습 스크립트는 두 번 실행하면 실패하는 것이 많아 이어서 하지 않는다. 프로비저닝을 끝내지 못한 VM에는 지킬
   작업이 없다고 보고 묻지 않는다. 프로비저닝은 노드 순서대로 하고 실패하면 멈추므로 보통은 뒤의 노드가 아직 프로비저닝 전이다.
   이름을 골라 `up`해 뒤의 노드를 먼저 마쳤다면 다시 만든 노드보다 먼저 설정했다고 알린다. `--no-provision`이면 하지 않고 기록도
   남기지 않는다(다음 `up`에서 한다). VM 상태별로는
   베이그런트 `action_start`와 같다: 실행 중이면 SSH 로그인을 기다린 뒤 프로비저닝만 하고 저장됨이면 다시 시작한 뒤 프로비저닝하고
   일시 정지면 풀기만 한다.

## 노드 상태

상태는 실습 폴더의 `.k8slab/`에 노드마다 둔다: VM 이름, VM UUID, 프로비저닝 상태(없음, 시작함, 마침). `.k8slab/` 안에 `*`만 적은 `.gitignore`를
만든다(강의 저장소는 `.vagrant/`만 무시한다). SSH 포트는 상태에 두지 않고 VM의 포워딩 규칙에서 읽는다.

| 상태 | `up`이 하는 일 |
|---|---|
| 기록 없음, 같은 이름의 VM 없음 | 만들고 부팅하고 프로비저닝 |
| 기록 없음, 같은 이름의 VM 있음 | 멈추고 알린다(다른 폴더나 베이그런트가 만든 VM. 베이그런트가 만들었으면 `vagrant destroy`를 안내) |
| 기록 있음, VM이 없음(밖에서 지움) | 기록을 지우고 새로 만든다 |
| 이름만 기록됨(복제한 뒤 UUID를 적기 전에 중단됨) | 그 이름의 VM이 있으면 이어받고 없으면 새로 만든다 |
| VM 저장됨(saved) | 규칙을 바꿀 수 없으므로 SSH 포트가 사용 중이면 멈춘다(베이그런트 `action_resume`). 아니면 다시 시작한다(아래 "저장된 상태에서 시작하기") |
| VM 멈춤, 프로비저닝 마침 | 부팅만 한다 |
| VM 실행 중, 프로비저닝 마침 | 건너뛴다 |
| VM 있음, 프로비저닝 없음(만든 뒤 중단됨, `--no-provision`) | 부팅하고 프로비저닝을 이어서 한다. 베이그런트도 프로비저닝 표시가 없으면 실행 중인 VM을 프로비저닝한다(`action.rb`) |
| VM 있음, 프로비저닝 시작함(도중 실패) | 다시 프로비저닝하지 않고 `destroy` 뒤 `up`을 안내한다. 베이그런트는 첫 프로비저닝 직전에 표시를 남긴다(`action/builtin/provision.rb`) |

### 저장된 상태에서 시작하기 (0.3.7, 0.3.8)

실행 중에 만든 스냅샷으로 되돌리면 VM은 저장됨 상태가 된다. 이 VM을 그냥 시작하면 네트워크 카드가 데이터를 보내지 못할 수 있다(게스트 커널의
`Detected Tx Unit Hang`). 노드가 NotReady가 되거나 SSH로 접속할 수 없고 스스로 풀리지 않는다.

- 원인: VirtualBox의 e1000 카드는 저장된 상태를 읽으면 링크를 5초 동안 내렸다가 올린다(`DevE1000.cpp`의 `e1kR3LoadDone`). 다른 네트워크로 옮긴
  게스트가 주소를 다시 받게 하려는 것이다. 저장할 때 보내던 패킷이 있으면 그 5초 동안 게스트의 드라이버가 카드를 여러 번 초기화한다. 초기화가
  겹치면 카드의 보내기 기능이 멈춘다. 7.2.24에도 같은 코드가 있다.
- 그래서 저장된 상태에서 시작할 때만 링크를 내리는 시간을 0으로 둔다(extradata `VBoxInternal/Devices/e1000/<번호>/Config/LinkUpDelay`). 0이면
  VirtualBox가 링크를 내리지 않는다. 실습 VM은 NAT와 고정 IP를 사용하므로 주소를 다시 받을 필요가 없다. VirtualBox는 이 값을 시작할 때만
  읽으므로 시작한 뒤에 지운다. VM에 없는 카드의 값을 넣으면 VM이 시작되지 않으므로 있는 카드에만 넣는다.
- 같은 스냅샷들을 되돌려 비교했다(arm64). 그냥 시작하면 VM 27대 가운데 10대의 네트워크가 끊겼다. 0으로 두면 k8slab으로 되돌린 것을 포함해 42대가
  모두 정상이었다. 게스트의 재부팅, `ip link`로 카드를 내렸다가 올리기, 가상 케이블을 뺐다가 다시 연결하기도
  그대로 된다.

VM은 저장한 때에서 이어지므로 그때의 시계와 연결도 그대로 갖고 있다. 그래서 SSH가 되면 게스트에서 명령을 1번 실행한다(0.3.8,
`guest::after_resume`). 실패해도 계속한다. 그대로 두어도 대부분 스스로 풀리지만 시간이 더 걸린다. 일시 정지한 VM에는 하지 않는다.

- 시계: 저장한 때에 머문다. `systemd-timesyncd`는 다음에 확인할 때까지(최대 34분) 맞추지 않는다. 늦으면 호스트의 시각으로 맞춘다. 시계가 바뀌면
  `systemd-timesyncd`가 바로 NTP로 다시 맞춘다. NTP가 막힌 곳에서도 호스트의 시각으로는 맞는다.
- 다른 노드와의 연결: 노드마다 저장한 때가 달라 TCP 연결이 서로 맞지 않는다. kubelet은 40초쯤 지나야 알고 다시 연결한다. 그사이 컨트롤 플레인은 소식이
  없는 워커를 NotReady로 바꾼다. 그래서 같은 대역(/24)의 다른 주소와 맺은 TCP 연결을 끊는다(`ss -tK`). 프로그램은 바로 다시 연결한다. SSH는 NAT로
  들어오므로 끊기지 않는다.
- 호스트의 접속: Windows는 답이 없는 주소를 다시 묻는 간격을 늘린다. VM이 꺼져 있는 동안 브라우저 등이 계속 접속을 시도했으면 VM이 켜진 뒤에도 1분 가까이
  접속되지 않는다. 0.3.6까지는 링크가 올라올 때 VM이 자기 주소를 알렸지만 이제 링크를 내리지 않는다. VM이 호스트의 주소를 먼저 물으면(ARP) 호스트도
  바로 안다. 방화벽이 `ping`에 답하지 않아도 된다. LoadBalancer 주소는 MetalLB가 대신 답하는 주소라 이 방법으로 알리지 못한다. 그 주소로 계속 접속을
  시도하고 있었으면 마지막 VM이 켜진 뒤 10초쯤 더 걸릴 수 있다.

## SSH 포트 (`action/builtin/handle_forwarded_port_collisions.rb`)

- 부팅할 때마다 노드별로 정한다. 다른 실행 중인 VM이 그 포트로 포워딩하거나, 그 포트에 TCP로 접속되거나, `0.0.0.0`에 그 포트로
  묶을 수 없으면 사용 중이다. 마지막 확인은 Windows가 Hyper-V, WSL2, Docker용으로 예약해 둔 포트를 잡기 위해서다(아무도 듣지
  않아 접속 확인으로는 비어 보인다). 묶기만 하고 듣지(listen) 않는다. 들으면 Windows 방화벽이 k8slab.exe의 통신을 허용할지 묻는
  창을 띄운다.
- macOS와 Linux에서는 SO_REUSEADDR을 켜고 묶는다. VM이 꺼질 때 VirtualBox 쪽이 먼저 닫은 연결(`halt`가 보낸 SSH, 열어 둔
  SSH 클라이언트)은 그 포트에 TIME_WAIT를 약 30초 남긴다. 켜지 않으면 이를 사용 중으로 보아 `halt` 직후 `up`에서 포트를
  2200으로 바꾸고, 저장된 VM의 `snapshot restore`는 멈춘다. VirtualBox는 TIME_WAIT가 있어도 그 포트로 시작한다. 다른 프로그램이
  듣는 포트는 켜도 묶지 못한다. Windows에서는 켜지 않는다(듣는 포트도 묶게 되고, TIME_WAIT가 묶기를 막지 않는다).
- 사용 중이면 2200~2250에서 사용 중이 아닌 가장 낮은 포트로 바꾸고 알린다. 앞 노드가 선택한 포트도 사용 중으로 본다.
- 포트를 지정하지 않은 노드(2판 책 2.1.3)는 2222를 먼저 사용하고 사용 중이면 2200부터 찾는다. 이 규칙은 `127.0.0.1`에만 연다.
  강의처럼 포트를 지정한 규칙은 모든 주소에 연다.
- 바뀐 포트는 기억하지 않고 부팅할 때마다 다시 정한다. 새로 복제한 VM에는 box의 기본 규칙(ssh 2222)이 따라와서 VM의 규칙을
  지난번 포트로 볼 수 없다. 조건이 같으면 같은 포트가 나온다.

## box (`action/builtin/handle_box.rb`)

- 캐시에 box가 있으면 카탈로그를 읽지 않는다. `box_version`이 없으면 캐시 여러 곳을 통틀어 가장 높은 버전을 사용하고 같은 버전이면
  `~/.k8slab/boxes`의 것을 사용한다. 베이그런트와 같다.
- 캐시에 없을 때만 카탈로그(`[lab]`의 `box_url`, 없으면 `https://box.kuberneteslab.dev/<box 이름>`)를 읽어 `box_version` 또는
  가장 높은 버전을 받고 SHA-256을 확인한 뒤 푼다(`boxes::fetch`, 1.0.0 box는 gzip tar).
  - 선택(`lib/vagrant/box_metadata.rb`): VirtualBox용이고 아키텍처가 정확히 같은 box만 선택한다. `box_version`은 정확히 같은 버전만
    찾는다(대상 Vagrantfile은 버전 1개만 적는다). 카탈로그에 그 버전이나 아키텍처가 없으면 있는 버전을 알리고 멈춘다(정한 것 6).
    `checksum_type`은 sha256만 받는다.
  - 받으면서 바로 `<캐시>/<버전>/<아키텍처>/virtualbox.part`에 풀고 SHA-256도 함께 계산한다. 다 받은 뒤 값이 다르거나 `box.ovf`가
    없으면 푼 것을 지운다. 맞으면 이름을 `virtualbox`로 바꾼다. 베이그런트는 box 파일을 다 받은 뒤 푸는데, k8slab은 box 파일을 따로
    두지 않아 디스크(약 1 GB)와 시간을 아낀다. 도중에 멈추면 다음 `up`에서 처음부터 다시 받는다(이어 받기는 없다). `box.ovf`가 없는
    `virtualbox` 폴더(손으로 지운 경우 등)는 지우고 다시 받는다.
  - 같은 box를 받는 k8slab이 여럿이면(실습 폴더 2개에서 동시에 `up`) `virtualbox.lock` 파일 잠금으로 1개씩 받는다. 나중에 시작한
    쪽은 기다렸다가 먼저 받은 box를 사용한다. 베이그런트도 이 단계를 잠근다(`box_add.rb`, 베이그런트는 오류로 멈춘다). 잠금은
    프로세스가 끝나면(Ctrl-C 포함) OS가 풀므로 남은 잠금 때문에 멈추지 않는다. 정한 것 9(`up` 동시 실행에 잠금을 두지 않음)는 VM
    단계의 이야기다. box를 받는 몇 분 동안은 VM이 아직 없어 두 번째 실행이 멈추지 않기 때문에 이 단계만 잠근다.
  - HTTP: 접속 30초, 받는 도중 60초 동안 아무것도 오지 않으면 멈춘다. 실패하면 원인(연결 종료, 디스크 부족 등)까지 알린다.
  - 프록시는 curl(베이그런트가 사용한다)과 같은 규칙으로 정한다. https는 `https_proxy`, `HTTPS_PROXY`, http는 `http_proxy`, 없으면
    `all_proxy`, `ALL_PROXY`이고 `no_proxy`, `NO_PROXY`에 맞는 호스트는 거치지 않는다. SOCKS 프록시도 사용한다. ureq의 기본
    규칙은 `ALL_PROXY`를 먼저 보아 curl과 다르다.
  - 인증서는 OS의 인증서 저장소로 확인한다(rustls-platform-verifier). 회사나 학교 네트워크, 백신이 HTTPS를 검사하려고 OS에 넣어 둔
    인증서도 믿는다. Windows의 베이그런트(curl, Schannel)도 OS 저장소를 사용한다.
  - 받은 만큼(%)은 진행 화면에 보여 준다. 줄로 남길 때는 10%마다 1줄씩 출력한다(아래 "진행 화면").
- 캐시: `~/.k8slab/boxes/`. 베이그런트가 받아 둔 box(`$VAGRANT_HOME` 또는 `~/.vagrant.d`의
  `boxes/sysnet4admin-VAGRANTSLASH-Ubuntu-k8s/<버전>/<아키텍처>/virtualbox`)도 다시 사용한다.
- 아키텍처는 실행할 때의 호스트로 정한다(`boxes::host_arch`). macOS는 `sysctl hw.optional.arm64`로 Rosetta로 돌아도 실제 CPU를
  본다. Windows는 amd64다(Windows on ARM은 지원하지 않는다).

## 프로비저닝 (`provisioners/shell/provisioner.rb`, `communicators/ssh/communicator.rb`, `kernel_v2/config/ssh.rb`)

게스트에서 실행하는 명령은 모두(게스트 설정 포함) 베이그런트 SSH 통신기의 `execute`처럼 보낸다. SSH 사용자(vagrant)로 `bash -l`(root가
필요하면 `sudo -E -H bash -l`)을 PTY 없이 실행하고 표준 입력에 아래를 보낸 뒤 입력을 닫는다(EOF). 출력은 표시(`<표시>`, 베이그런트와 같은
값)가 나오기 전까지 버린다. 로그인 셸이 찍는 배너가 섞이지 않게 하기 위해서다.

```
export TERM="vt100"
printf '<표시>'
(>&2 printf '<표시>')
<명령>
exit
```

종료 코드를 받은 뒤에도 서버가 채널을 닫을 때까지 남은 출력을 받는다. sshd는 종료 코드를 남은 출력보다 먼저 보낼 수 있다(CI의
sshd에서 표준 오류가 종료 코드 뒤에 왔다). 강의 스크립트는 `(sleep 540 && kubectl apply ...)&`처럼 작업을 띄워 두고 끝나는데 그 작업이
출력을 잡고 있으면 서버가 채널을 닫지 않는다. 그때는 1초 뒤 채널을 닫고 다음으로 넘어간다. 베이그런트는 종료 코드를 받으면 바로
닫는다. 띄운 작업은 게스트에서 계속 실행된다. 기다리면 컨트롤 플레인에서
9~12분 멈춘다. 또 B.015처럼 그 작업이 워커에 레이블을 붙이는 실습은 워커가 아직 없어 레이블이 붙지 않는다. 표준 입력을 보내는 동안에도
출력을 읽는다. 원격 명령이 입력을 다 읽기 전에 끝나도(권한 없음 등) 멈추지 않고 오류를 알리기 위해서다.

파일은 SSH 사용자로 올린다. 먼저 `mkdir -p "<폴더>"`를 실행한다. 베이그런트는 SCP를 사용하고 k8slab은 `cat > <경로>`로 받는다. 새
파일의 권한은 SCP(`scp -t`)처럼 원본 파일의 권한에서 umask를 뺀 값이고 이미 있는 파일은 권한을 그대로 둔다. 원본 권한은 베이그런트가
보내는 값과 같다. 셸 프로비저닝 스크립트와 netplan 내용은 Ruby `Tempfile`에 넣어 올리므로 0600이다. `copy`는 호스트 파일의 권한이다
(Windows에서 Ruby는 일반 파일을 0644로 알린다). box의 vagrant 사용자는 umask가 002라서 그냥 `cat`으로 받으면 0664가 된다.

- `script`, `inline`
  - 스크립트(inline은 명령을 담은 파일)를 `/tmp/vagrant-shell`에 올리고 `chown -R vagrant /tmp/vagrant-shell`(실패해도 넘어간다). 그다음
    root로 `chmod +x '/tmp/vagrant-shell' && 이름="값" /tmp/vagrant-shell "인자1" "인자2"`를 실행한다. 작업 위치는 `/home/vagrant`,
    `sudo -H`라서 HOME은 `/root`다.
  - args와 env 값은 큰따옴표로 감싸고 안의 `"`는 `"\""`로 바꾼다(`quote_and_escape`). 그래서 `$PATH`는 게스트 셸이 펼친다.
    Vagrantfile의 args가 목록이 아니라 값 1개이면 베이그런트는 따옴표 없이 넣는다. 대상 Vagrantfile에서 그런 값은 숫자, IP, 버전뿐이라
    따옴표가 있어도 결과가 같다.
  - bash는 파이프에서 1바이트씩 읽으므로 스크립트가 실행될 때 표준 입력에는 `exit` 줄과 EOF만 남는다. 그래서 `cp -i`(starter.kit
    `controlplane_node.sh`) 같은 묻는 명령이 멈추지 않고 `exit`을 답으로 읽는다.
  - 종료 코드가 0이 아니면 멈추고 다음 노드로 넘어가지 않는다. 출력(표준 출력, 표준 오류)은 아래 "진행 화면"대로 보여 준다.
  - CRLF는 LF 1개로 바꾼다. 의도한 차이다. 베이그런트(`gsub(/\r\n?$/, "\n")`)는 다음 줄이 이어지는 CRLF를 LF 2개로 바꿔서 줄 끝 `\`로
    이어지는 명령이 끊긴다. 강의 저장소 5개에는 `.gitattributes`가 없어 Windows에서 클론하면 스크립트가 CRLF가 되고 대상 Vagrantfile이
    프로비저닝하는 스크립트 93개 중 55개가 줄 끝 `\`를 사용한다. k8slab은 LF로 클론했을 때와 같은 결과를 낸다.
  - 강의 스크립트는 작업 위치에 의존한다(`controlplane_node.sh`가 `/home/vagrant`에서 받은 저장소를 `$HOME`으로 옮긴다).
- `copy`: 줄바꿈을 바꾸지 않고 그대로 SSH 사용자로 올린다(`provisioners/file/provisioner.rb`). `to`는 베이그런트처럼 게스트 셸로
  펼친다(`echo; printf <경로>`, `guests/linux/cap/shell_expand_guest_path.rb`). 상대 경로는 홈 기준이고 `/`로 끝나면 그 폴더 안에 원본
  이름으로 둔다. 폴더 복사는 사용하는 곳이 없어 오류로 알린다.
- `reboot`(4단계, 만들지 않았다): 만든다면 스크립트가 끝나면 실패했어도 재부팅한다(베이그런트와 같다). 재부팅 전과 뒤의 부팅 ID
  (`/proc/sys/kernel/random/boot_id`)를 비교해 실제로 다시 부팅됐는지 확인한 뒤 다음 프로비저닝으로 넘어간다(`guests/linux/cap/reboot.rb`).
- 알려진 차이: 베이그런트는 첫 접속에서 공개된 기본 키를 VM마다 새 키로 바꾼다. k8slab은 비밀번호로 접속하고 키를 바꾸지 않는다.
  키에 의존하는 강의 스크립트는 없다.

## 기본 실습 (`src/default_lab.rs`, `labs/default/`)

실습 폴더가 아닌 곳에서 `k8slab up`만 실행해도 검증된 최신 쿠버네티스 4노드를 만든다. 구성은 learning.kit의 B.001/U(All-in-one)와
같다.

- 설정 파일(k8slabfile, Vagrantfile)이 없는 폴더에서 이름 없이 `up`하거나 `up default`하면 버전, 필요한 자원, 둘 곳을 보여 주고
  묻는다(`[y/N]`). y이면 템플릿을 그 폴더에 적고 그것으로 `up`한다. 설정 파일이 있는 폴더에서 `default`는 노드 이름이다(define이 없는
  Vagrantfile의 노드).
- `init`은 템플릿만 적는다. 빈 폴더이면 묻지 않는다.
- 홈, 루트, 임시 폴더이거나 다른 파일이 있는 폴더(점으로 시작하는 것은 빼고 본다)이면 새 폴더 `k8slab-default`(있으면 `-2`, `-3`)에
  두자고 묻는다. 끝나면 `cd`할 폴더를 알린다. 그 자리에 전에 만든 기본 실습이 있으면 그것을 시작할지 묻는다. VM 이름이 같아 2개를
  함께 둘 수 없기 때문이다.
- 입력이 터미널이 아니면 만들지 않고 방법을 알린다. 이미 있는 파일은 덮어쓰지 않는다.
- 템플릿은 `https://k8slab.kuberneteslab.dev/labs/default/`(공개 저장소 main의 `labs/default/`)에서 받는다. k8slabfile을 먼저 받고
  거기에 적힌 스크립트를 받으므로 파일 목록을 따로 두지 않는다. 그래서 버전을 올릴 때 k8slab을 새로 릴리스하지 않아도 된다. 받지
  못하거나 이 버전의 k8slab이 읽지 못하는 내용이면 실행 파일에 넣어 둔 템플릿(릴리스할 때의 것)을 사용하고 이유를 알린다. 파일 이름은
  같은 폴더의 이름만 받는다(`../` 같은 경로는 거절한다).
- 버전은 템플릿 k8slabfile의 `[vars]`에 있다. 쿠버네티스와 containerd는 마이너만 적고 설치할 때 그 마이너의 가장 높은 패치를 받는다.
- containerd는 Docker Hub(`docker.io`) 이미지를 `mirror.gcr.io`에서 먼저 받는다(`k8s_pkg_cfg.sh`, 시험용 실습도 같다). 로그인하지 않은
  Docker Hub는 IP마다 1시간에 100번까지라 여러 명이 같은 IP를 사용하는 강의실에서 넘기 쉽다. `/etc/containerd/certs.d/docker.io/hosts.toml`에
  미러를 `pull`과 `resolve`로 두고 `server`에 Docker Hub를 둔다. 미러에 없거나(404) 미러가 답하지 않으면 containerd가 Docker Hub에서 받는다.
  로그인해야 받을 수 있는 이미지도 미러가 404로 답하므로 Docker Hub로 넘어간다(로그인 정보로 받는 것까지는 확인하지 않았다). 없는 이미지나 권한이 없는
  이미지의 오류는 `pull access denied`에서 `not found`로 바뀐다. containerd가 먼저 물은 미러의 답을 보여 주기 때문이다.
  태그를 다이제스트로 바꾸는 것(`resolve`)까지 미러에 맡기는 것은 한도를 넘으면 Docker Hub가 다이제스트만 묻는 요청도 거절해
  `imagePullPolicy: Always`인 파드가 뜨지 않기 때문이다. 실습의 구성 요소는 quay.io, registry.k8s.io, ghcr.io에서 받으므로 이 설정과
  관계없다(cks의 Istio만 Docker Hub이고 Istio 저장소에는 한도가 없다). Podman(ckad)과 도커(cks의 w1)는 바꾸지 않았다. 특히 도커의
  `/etc/docker/daemon.json`은 cks에서 직접 수정하는 연습을 하는 파일이라 만들어 두지 않는다.
- containerd의 `use_local_image_pull`을 `true`로 바꾼다(`k8s_pkg_cfg.sh`, 시험용 실습도 같다). 이미지를 받다가 멈추면 `up`이 끝나지 않기 때문이다.
  containerd에는 5분 동안 진행이 없으면 끊는 제한(`image_pull_progress_timeout`)이 있다. 기본 방식(transfer service)은 1 MiB씩 모아 기록한 양으로
  진행을 보고, 기록한 것이 없으면 받는 중이 아니라고 본다. 그래서 1 MiB를 받기 전에 멈추면 제한이 듣지 않는다. 이전 방식은 받은 바이트를 바로 세므로
  5분 뒤에 끊고, kubeadm과 kubelet이 다시 받는다. containerd 2.4.3에서 층을 358 KB만 보내고 멈추는 레지스트리로 확인했다. 고치는
  PR(containerd/containerd#14791)이 있으므로 고친 버전이 나오면 이 설정을 지운다.
- 템플릿에 파일을 더하면 `src/default_lab.rs`의 `BUILTIN`에도 더한다(시험이 확인한다).
- 이미 만든 기본 실습 폴더(k8slabfile의 그룹이 `/k8slab-default`)에서 VM을 새로 만들 때(이 폴더의 VM이 1대도 없을 때) 템플릿 주소의
  k8slabfile을 받아 `[vars]`를 비교한다. 워커 수 `N`은 비교하지 않는다. 다르면 다른 값을 표로 보여 주고 최신 구성으로 바꿔서 다시
  만들지 묻는다(`[y/N]`). 같은 구성으로는 1번만 묻는다. 물은 구성을 `.k8slab/default-offer`에 적어 두므로(`destroy`해도 남는다)
  템플릿이 다시 바뀌어야 다시 묻는다. 입력이 터미널이 아니면 안내만 1번 보여 주고 그대로 만든다. 받지 못하면 아무것도 보여 주지
  않는다. 이미 있는 VM을 부팅할 때는 받지 않는다.
- `up --update`는 묻지 않고 바꾼다. `[vars]`가 같아도 이 폴더의 파일이 템플릿과 다르거나 없으면 바꾼다(0.3.5). 버전은 그대로이고
  스크립트만 수정한 템플릿이 이미 만든 폴더에도 전달되게 하기 위해서다. 옵션 없이 `up`할 때는 스크립트만 다른 것을 묻지 않는다. 사용자가
  직접 수정했을 수 있기 때문이다. VM이 있으면 바꾸지 않고 `destroy -f`를 안내하고 기본 실습 폴더가 아니면 오류로 알린다.
- 바꿀 때는 다른 파일만 `.k8slab/backup-<시각>/`에 복사한 뒤 템플릿 파일로 덮어쓰고 그 이름을 보여 준다. k8slabfile은 글자가 아니라 값을
  비교한다. 주석을 달거나 칸을 맞춘 것만으로 바꾸지 않기 위해서다. 워커 수 `N`은 이 폴더의 값을 그대로 둔다.

## 시험용 실습 (`labs/cks/`, `labs/ckad/`, `labs/cka/`)

CKS, CKAD, CKA 시험을 연습할 클러스터를 기본 실습과 같은 방법으로 만든다. 문제는 넣지 않고 환경만 만든다. 0.3.0에서 더했다.

- 설정 파일이 없는 폴더에서 `up <실습 이름>`처럼 이름 1개를 주면 그 실습을 만든다. 실습 이름은 영문 소문자, 숫자, `-`만 받는다
  (`default_lab::is_name`). 템플릿은 `https://k8slab.kuberneteslab.dev/labs/<이름>/`에서 받는다. 받지 못하면 실행 파일에 넣어 둔 것을
  사용한다. 넣어 둔 것도 없는 이름이면 이 폴더에 설정 파일이 없다는 것과 함께 오류로 알린다(노드 이름을 준 것일 수 있다). 실행
  파일에 없는 이름도 받을 수 있으면 만들므로, 실습을 더할 때 k8slab을 새로 릴리스하지 않아도 된다.
- 새 폴더 이름은 `k8slab-<이름>`, VirtualBox 그룹은 `/k8slab-<이름>`, VM 이름은 `<노드>(k8slab-<이름>)`이다. 그룹으로 그 폴더가 어느
  실습인지 알아본다(`default_lab::name_of`). 그래서 최신 구성 알림과 `up --update`가 기본 실습과 같은 방식으로 동작한다. 받는 주소만
  그 실습의 것이다. 워커 수 `N`이 없는 실습(cks)은 안내에서 워커 수를 유지한다는 말을 뺀다.
- 그 폴더 안에서 `up <그 실습 이름>`은 모든 노드를 뜻한다(`main.rs`의 `node_names`). 처음 만들 때의 명령을 그 폴더에서 다시
  실행해도 되게 하기 위해서다. 같은 이름의 노드가 있으면 노드 이름으로 본다.
- `init <이름>`은 그 실습의 파일만 적는다. 이름이 없으면 기본 실습이다.
- 모든 실습은 같은 IP(192.168.1.10, 192.168.1.101~)와 SSH 포트를 사용한다. 메모리를 8~10 GB 사용해 함께 실행하지 않는 것을 전제로
  했다. 호스트 전용 네트워크도 1개로 유지한다. 만들기 전 안내에서 한 번에 1개만 실행하라고 알린다. 같은 IP를 사용하는 다른 VM이
  실행 중인지는 검사하지 않는다.
- 쿠버네티스 마이너는 지금 시험의 버전으로 고정한다. 기본 실습처럼 최신 버전을 따라가지 않는다. 시험 버전이 바뀌면 템플릿의
  `k8s_minor`와 구성 요소 버전을 올리고 실제 VM으로 확인한 뒤 main에 올린다.
- 템플릿에 파일을 더하면 `src/default_lab.rs`의 `BUILTIN`에도 더한다(시험이 확인한다).

### cks

노드는 컨트롤 플레인 1대(CPU 2개, 4 GB)와 워커 2대(CPU 2개, 3 GB)다. 워커 2대의 구성이 서로 달라 `count`와 `N`을 사용하지 않는다.

- CNI는 Cilium이다. NetworkPolicy와 CiliumNetworkPolicy를 함께 연습하기 위해서다. 파드 주소 범위를 172.16.0.0/16으로 지정한다.
  Cilium의 기본 범위(10.0.0.0/8)는 VirtualBox NAT 망(10.0.2.0/24)과 겹친다. operator는 1개만 둔다. 설치 뒤에는 DaemonSet과 노드가
  Ready가 될 때까지 기다린다(`cilium status --wait`는 화면을 다시 그리는 출력이 수백 줄 남아 사용하지 않는다).
- Istio는 `istioctl manifest generate | kubectl apply`로 설치한다. `istioctl install`은 모든 구성 요소가 뜰 때까지 기다리는데 이때는
  워커가 아직 없어 프로비저닝이 오래 멈춘다. minimal 프로필(istiod만)이고 istiod의 요청 자원을 CPU 100m, 메모리 256Mi로 낮춘다
  (기본값 500m, 2048Mi는 이 크기의 노드에 무겁다).
- Falco는 deb 패키지로 모든 노드에 설치하고 systemd 서비스 `falco-modern-bpf`로 실행한다. 설치할 때 드라이버를 묻는 대화 상자가
  뜨지 않도록 환경 변수로 modern eBPF를 지정한다.
- `w2-k8s`에는 쿠버네티스를 한 패치 낮게 설치한다(`k8s_pkg_cfg.sh`의 세 번째 인자 `prev`). 패키지 저장소에 있는 그 마이너의
  패치 중 두 번째로 높은 것이다. 노드 업그레이드를 연습하기 위해서다.
- `w1-k8s`에는 containerd 옆에 도커를 설치한다. 도커가 시작할 때 IP 포워딩을 직접 활성화하면 FORWARD 체인의 기본 정책을
  DROP으로 바꿔 파드 통신이 차단될 수 있다. 그래서 도커를 설치하기 전에 sysctl 설정 파일로 IP 포워딩을 활성화해 둔다.
- ingress-nginx는 공식 정적 매니페스트(cloud)로 설치하고 MetalLB가 LoadBalancer IP를 준다. Ingress와 TLS를 연습하기 위해서다.
- etcdctl과 etcdutl은 kubeadm이 띄운 etcd 이미지의 버전과 같은 것을 받는다.
- gVisor와 Kata Containers는 넣지 않았다.

### ckad

기본 실습의 스크립트를 그대로 복사하고 `ckad_tools.sh` 1개를 더했다. 같은 이름의 스크립트는 기본 실습의 것과 같게 둔다(시험이
확인한다). 워커는 2대다.

- `ckad_tools.sh`는 ingress-nginx, Podman, yq를 더한다. Podman은 Ubuntu universe 저장소에 있어 이 스크립트에서 `apt-get update`를
  전체로 1번 한다(`k8s_pkg_cfg.sh`의 빠른 갱신은 쿠버네티스와 도커 저장소만 받는다).
- Podman 패키지에는 CNI 설정 파일(`/etc/cni/net.d/87-podman-bridge.conflist`)이 들어 있다. Calico가 자기 설정을 적기 전에 이 파일이
  생기면 containerd가 이 파일을 읽어 노드가 Ready가 된다. 그때 만들어진 파드(CoreDNS 등)는 Podman 브리지 주소(10.88.0.0/16)를
  받는다. 다른 노드에서는 그 주소로 갈 수 없다. Podman은 netavark를 사용해 이 파일을 읽지 않으므로 dpkg의 `path-exclude`로
  설치에서 뺀다.

### cka

기본 실습의 스크립트를 복사하고 `k8s_pkg_cfg.sh`에 세 번째 인자(`prev`)를 더했다. 그 밖의 같은 이름의 스크립트는 기본 실습의 것과
같게 둔다(시험이 확인한다). 워커는 2대다.

- 모든 노드에 쿠버네티스를 한 패치 낮게 설치한다. 컨트롤 플레인부터 올리는 클러스터 업그레이드를 연습하기 위해서다. `kubeadm init`은
  설치된 kubeadm의 버전으로 초기화하므로(`controlplane_node.sh`) 컨트롤 플레인 구성 요소도 그 버전이다. 높은 패치는 같은 패키지
  저장소에 있다.
- `cka_tools.sh`는 ingress-nginx와 etcdctl, etcdutl을 더한다. NGINX Gateway Fabric은 기본 실습 그대로 둔다(Gateway API 연습).

## 진행 화면 (`src/progress.rs`)

4노드는 빠른 PC에서 약 5분, 느린 PC에서 13~18분이 걸린다. 기다리는 사람이 무엇을 하는지, 얼마나 남았는지 알고 멈추지 않았다는 것을 알 수 있어야 한다.
베이그런트처럼 스크립트 출력을 모두 흘려보내면 수백 줄이라 필요한 내용을 찾기 어렵다.

- 시작하기 전에 할 일을 모두 적는다: box와 기본 VM 준비(필요할 때), 노드마다 부팅과 프로비저닝 항목. 끝난 단계는 걸린 시간과 함께
  1줄로 남긴다.
- 터미널이면 맨 아래에 지금 단계와 그 출력의 마지막 3줄, 남은 일(지금 노드는 단계마다, 다음 노드부터는 노드마다 1줄), 전체 진행률과
  남은 시간을 1초에 2번 다시 그린다. 30초 넘게 출력이 없으면 마지막 출력이 언제였는지도 보여 준다. 화면보다 길어지지 않게 남은 일을
  줄이고 긴 줄은 자른다(줄이 넘어가면 지울 줄 수가 맞지 않는다).
- 터미널이 아니거나 `K8SLAB_PROGRESS=plain`이면 모든 출력을 `    <노드>: `를 붙여 줄로 남기고 30초 동안 출력이 없으면 실행 중이라고
  알린다. Windows 콘솔이 제어 문자를 받지 못하면 이 방식으로 한다.
- 전체 출력은 어느 쪽이든 실습 폴더의 `.k8slab/logs/up-<시각>.log`에 남긴다(최근 20개). 줄마다 시작한 뒤 지난 시간(`[분:초]`)을
  붙인다. 실패하면 그 단계 출력의 마지막 40줄과 로그
  위치를 보여 준다.
- 남은 시간: 단계마다 걸린 시간을 `~/.k8slab/timings.json`에 적어 두고 다음에 사용한다. 노드 이름에서 순번과 버전 숫자를 빼고 적어 w1,
  w2가 같은 기록을 본다. 기록이 없으면 k8slabfile의 `secs`를 사용하고 끝난 단계가 보통보다 오래 걸린 만큼 남은 단계도 늘려 본다.
  둘 다 없는 단계가 남아 있으면(강의 실습을 처음 실행할 때) 지난 시간과 단계 수만 보여 준다.
- 스크립트가 `k8slab: `로 시작하는 줄을 출력하면 끝의 요약에 보여 준다(같은 줄은 1번). 설치된 버전처럼 접히면 안 되는 것에 사용한다.
- k8slabfile의 화면용 키는 실습 환경에 영향을 주지 않으므로 `convert --check`가 비교하지 않는다: `[lab]`의 `title`(첫 줄의 실습 이름),
  `provision` 항목의 `title`(스크립트 이름 대신 보일 제목)과 `secs`(보통 걸리는 초), `[[node]]`의 `note`(노드가 끝났는데 다른 노드가
  남아 있으면 보여 줄 안내. 컨트롤 플레인을 먼저 사용할 수 있다고 알릴 때 사용한다).
- `note`는 끝의 `==> Note`(reboot 알림)와 같은 모양으로 보여 준다: 앞뒤와 제목 뒤에 빈 줄, 첫 줄은 `==>` 제목, 들여 쓰지 않은 줄은
  설명(4칸), 들여 쓴 줄은 실행할 명령(6칸, 앞에 빈 줄). 전에는 단계 줄 사이에 끼어 눈에 띄지 않고 무엇을 하라는 것인지 알기
  어려웠다. 상자 모양도 생각했지만 오른쪽 테두리는 실습 폴더 경로가 길거나 창이 좁으면 어긋나고, 끝의 알림과 모양이 달라진다.
  다른 터미널은 보통 홈 폴더에서 열려 그대로 따라 하면 "No k8slabfile or Vagrantfile"로 실패하므로, 첫 명령
  앞에 실습 폴더로 가는 `cd <절대 경로>`를 넣는다(경로에 공백이 있으면 따옴표). 명령이 없는 안내에는 넣지 않는다.
  이번 `up`에서 그 노드를 프로비저닝했을 때만 보여 준다. `halt` 뒤 다시 켤 때는 cp 부팅 직후라 API 서버가 아직 뜨는 중이어서
  "ready"가 맞지 않기 때문이다. 기본 실습은 제목을 "You can start using the cluster now"로 두고 경로 줄 말고는 80칸 안에 두며
  `k8slab ssh cp-k8s`와 `sudo kubectl get nodes`를 보여 준다
  (`vagrant` 사용자의 kubeconfig는 따로 두지 않는다).
- Windows 기본 콘솔(conhost)은 커서가 보이는 창 밖에 있으면 커서를 창 아래 끝으로 끌어온 뒤 상대 이동(`ESC [ n A`)을 한다.
  그래서 사용자가 휠로 창을 올린 채 다시 그리면 보이는 창 안의 줄을 지우고 덮어썼다(2026-12-20 Windows PC에서 확인, 버퍼를 읽어
  행 번호로 확인). 또 기본 콘솔은 출력할 때마다 창을 가장 아래로 되돌리므로 다시 그리는 동안에는 위로 올려 둘 수 없었다.
  그래서 출력한 직후의 창 위치를 기억해 두고, 다시 그리기 전에 창이 그 뒤 움직였으면(사용자가 올렸다) 다시 그리지 않는다. 커서만
  보면 안 된다. 다시 그리는 줄이 앞보다 줄면 커서 아래에 빈 줄이 남아 창을 조금 올려도 커서가 창 안에 있다(출력이 많은 단계에서
  바로 내려오던 원인). 창 높이가 바뀐 것은 크기 조절로 보고 계속 그린다. 남길 줄(끝난 단계, 안내, 끝의 요약)이 생기면 적고, 다시
  그리는 줄이 창 밖에 있으면 먼저 창을 커서 쪽으로 되돌린다. 같은 PC에서 처음부터 하는 `up`에 5초마다 휠 메시지를 보내 확인했다
  (출력이 많은 단계에서도 다음 단계가 끝날 때까지 70~90초 머물고 화면 줄은 로그와 같다). Windows Terminal(ConPTY)은 창이
  움직이지 않는다.
- 기본 콘솔은 창 안을 클릭하면 선택 모드가 되어 Esc나 Enter로 풀 때까지 출력하는 프로그램이 모두 멈춘다. `up`도 멈춘다. cmd에서는
  `halt`가 이 때문에 약 14분 걸렸다(2026-12-20). 그래서 `up`, `halt`, `snapshot restore`가 도는 동안 빠른 편집 모드를 비활성화하고
  (`SetConsoleMode`) 끝나면 원래대로 되돌린다. 콘솔 설정은 프로세스가 끝나도 그 창에 남으므로 Ctrl-C와 창 닫기에서도 처리기
  (`SetConsoleCtrlHandler`)가 되돌린 뒤 기본 처리기로 넘긴다. 그래서 Ctrl-C에는 지금처럼 바로 끝난다. 입력이 콘솔이 아니거나 이미
  꺼져 있으면 아무것도 하지 않는다. 명령이 도는 동안에는 마우스로 글자를 선택할 수 없다.
- `✓`, `✗`는 Windows 10의 기본 콘솔 글꼴에 없을 수 있어 Windows Terminal과 VS Code 터미널이 아니면 `+`, `x`로 보여 준다.

## 구성과 의존성

| 위치 | 하는 일 |
|---|---|
| `src/vbox.rs` | `VBoxManage` 찾기, 실행(재시도, `LANG=C`), 출력 읽기. 시험에서는 가짜 실행기로 바꾼다 |
| `src/boxes.rs` | box 캐시, 카탈로그, 받기, 확인, 풀기 |
| `src/ssh.rs` | 내장 SSH: 로그인 대기, 로그인한 연결에서 명령 실행(표준 입력 보내기, 출력 받기) |
| `src/guest.rs` | 게스트에서 하는 일: 베이그런트 방식의 명령 실행, 파일 올리기, 호스트 이름, 고정 IP, 셸 프로비저닝, copy. SSH 연결은 가짜로 바꿔 시험한다 |
| `src/state.rs` | `.k8slab/` 상태 |
| `src/progress.rs` | 진행 화면과 로그, 단계별 시간 기록 |
| `src/default_lab.rs` | 기본 실습과 시험용 실습: 템플릿 받기, 둘 곳 정하기, 파일 적기 |
| `src/up.rs` | 흐름, 노드 상태 표, SSH 포트 선택 |

- HTTP: `ureq`(rustls, ring, platform-verifier, socks-proxy), 풀기: `tar`, `flate2`, 확인: `sha2`. 모두 순수 Rust이거나 `russh`와
  같은 `ring`, OS 라이브러리를 사용해 빌드 도구가 늘지 않는다. 파일 잠금은 표준 라이브러리(`File::lock`)를 사용한다
- SSH: `russh`를 `default-features = false, features = ["ring"]`로 사용한다. 암호 구현이 `ureq`와 같은 `ring` 1가지가 되고 Windows
  빌드에 CMake나 NASM이 필요 없다. 비동기라 `tokio`가 따라오지만 `src/ssh.rs` 안에서만 단일 스레드로 사용한다. SFTP는 사용하지 않는다.
- 이 의존성들은 빌드할 때 C와 어셈블리를 컴파일한다(`ring`). 실행할 때는 시스템 라이브러리가 필요 없다. Windows 실행 파일은
  `crt-static`으로 묶어 VC 런타임이 없어도 실행되게 한다.
- 더 단순한 내장 SSH는 없다. `ssh2`는 macOS에서 OpenSSL이 필요하고 `ssh-rs`는 2023년 뒤로 릴리스가 없다.

## 시험

CI에서는 VM을 띄울 수 없다. VM이 실제로 뜨는지는 실제 VM으로 단계마다 확인하고 아래는 자동으로 시험한다.

- 가짜 `VBoxManage` 실행기로: 노드 상태 표, 만들기 도중 실패 처리, 만드는 명령의 인자(시제품과 같은지)
- `VBoxManage` 출력 견본 읽기, 호스트 전용 네트워크와 대역 충돌 판단, SSH 포트 선택(앞 노드와 겹치는 경우 포함)
- box 캐시와 버전 선택, 카탈로그 읽기
- 프로비저닝 입력 문자열이 베이그런트가 만드는 것과 같은지(따옴표 포함), CRLF 바꾸기
- 진행 화면: 다시 그리는 줄, 실패했을 때의 마지막 출력, 줄로 남기는 방식, 남은 시간 어림(`src/progress.rs`), 단계를 알리는 순서
- Linux CI에서 실제 `sshd`로(비밀번호가 vagrant이고 sudo가 되는 vagrant 사용자를 만든다): 스크립트 올리기와 실행, 작업 위치와 HOME,
  env와 args 펼치기, 표준 입력 EOF, 종료 코드, `copy`. 위 "프로비저닝"의 내용을 VM 없이 확인한다(`tests/ssh.rs`). 같은 시험을 실습 VM에도
  실행할 수 있다(`K8SLAB_SSH_TEST_PORT=60010 cargo test --test ssh`). 호스트 이름과 고정 IP는 시험하는 기기를 바꾸므로 가짜 연결로만
  시험하고 실제 VM에서 확인한다

## 구현 순서

단계마다 독립 검토를 받고 실제 VM으로 확인한다.

1. VM 만들기, 네트워크, 부팅, SSH 로그인 대기, 상태(box는 캐시나 베이그런트가 받아 둔 것을 사용한다). Apple Silicon Mac, Intel Mac,
   Windows에서 띄워 본다.
2. 게스트 설정(호스트 이름, 고정 IP)과 프로비저닝(script, inline, copy, env, args), Linux CI의 `sshd` 시험
3. box 받기(카탈로그, SHA-256, 풀기)
4. reboot와 추가 디스크. 디스크를 붙일 컨트롤러는 box마다 다르다(arm64 `VirtIO Controller`, amd64 `SATA`). `showvminfo`에서 읽는다.
   만들지 않았다(정한 것 10).

## 정한 것 (2026-12-01)

| # | 질문 | 정한 것 | 이유 |
|---|---|---|---|
| 1 | VM 이름(`vm_name`)이 없는 노드를 VirtualBox에 어떤 이름으로 만들까(VMware 전용 폴더 2개의 10대, 2.1.3) | `<폴더 이름>_<노드 이름>`에서 영문, 숫자, `-`, `_` 밖의 글자를 뺀다(2.1.3은 `213_default`) | 베이그런트는 같은 규칙에 시각과 난수를 붙인다(`action/set_name.rb`). 빼면 다시 만들어도 이름이 같다 |
| 2 | 다른 폴더나 베이그런트가 같은 이름으로 만든 VM이 있으면 | 멈추고 겹치는 이름을 알린다 | 베이그런트도 오류다(VMNameExists). 다른 폴더의 VM을 지우거나 사용하지 않는다 |
| 3 | 폴더별 상태를 어디에 둘까 | 실습 폴더의 `.k8slab/` | 베이그런트의 `.vagrant/`와 같은 자리다 |
| 4 | box를 어디에 받아 둘까 | `~/.k8slab/boxes/`, 베이그런트가 받아 둔 box도 다시 사용한다 | 베이그런트를 사용한 수강생은 670~970 MB를 다시 받지 않는다 |
| 5 | 캐시에 box가 있는데 카탈로그에 더 높은 버전이 나오면 | 캐시의 것을 사용한다. 신규 버전을 받을 방법은 나중에 정한다 | 베이그런트도 box가 있으면 카탈로그를 보지 않는다. 수강생이 모르는 사이에 box가 바뀌지 않는다 |
| 6 | 카탈로그에 없는 버전(learning.kit `old-v1.23.1`의 0.5.1) | 오류로 알리고 멈춘다 | 카탈로그에는 1.0.0만 있다. 쿠버네티스 1.23 실습을 최신 box로 띄우면 결과가 달라질 수 있다. 0.5.1 box 파일은 남은 곳이 없어 카탈로그에 올릴 수도 없다(Vagrant Cloud 사본은 2026-12-31에 지워진다, 2026-12-02 확인). 베이그런트 캐시에 0.5.1이 있으면 4번 규칙대로 그것을 사용한다 |
| 7 | 연결 복제를 사용할까(기본 VM 1대가 VirtualBox 목록의 `/k8slab-base` 그룹에 보인다) | 사용한다 | VM마다 디스크 전체를 가져오지 않아 디스크를 적게 사용한다. 시간은 시제품과 베이그런트가 비슷했다(4분 2초, 4분 14초) |
| 8 | SSH 로그인 방법 | 비밀번호(vagrant/vagrant), 호스트 키는 확인하지 않는다 | box가 이미 허용한다(실습 스크립트가 sshpass를 사용). 키 파일을 배포할 필요가 없다 |
| 9 | 같은 폴더에서 `up`을 동시에 2개 실행하면 | 잠금을 두지 않는다 | 강의, 책, 자동화 스크립트에 같은 폴더에서 `vagrant`를 동시에 실행하는 곳이 없다. 실수로 2번 실행해도 2번째 실행은 같은 이름의 VM을 보고 멈춘다(2번) |
| 10 | reboot와 추가 디스크를 k8slabfile에 어떻게 적을까 | 만들지 않는다(2026-12-02) | 대상 Vagrantfile 중 사용하는 것이 없다. 필요해지면 그때 정한다 |

Windows에서 호스트 전용 어댑터를 처음 만들 때는 VirtualBox가 관리자 권한(UAC) 창("VirtualBox Interface", Oracle America, Inc.)을
2번 띄운다. 어댑터 만들기(`hostonlyif create`)와 IP 지정(`hostonlyif ipconfig`)이 각각 권한을 요청한다. 베이그런트도 같은 두 명령을
사용한다. 두 명령을 관리자 권한 프로세스 하나에서 실행하면 창이 1번으로 줄지만 관리자 권한의 VBoxManage는 VBoxSVC를 따로 띄워
일반 권한의 VM 목록과 섞일 수 있고, 창도 서명 없는 k8slab.exe나 PowerShell의 것으로 바뀌어 그렇게 하지 않는다. 어댑터는 지우지
않으므로(`docs/commands.md` 정한 것 3) PC마다 처음 1번만 뜬다.

Windows 하이퍼바이저(Hyper-V, 가상 머신 플랫폼, WSL2, 메모리 무결성 등)가 켜져 있으면 VirtualBox는 VT-x를 직접 사용하지 못하고
Hyper-V를 거쳐(NEM) VM을 실행한다. k8slab은 CPUID의 하이퍼바이저 비트로 이 상태를 알아내고, SSH 로그인을 기다리다 실패하면 끄는
방법을 오류에 붙인다.

부팅할 VM이 있으면 네트워크와 box를 건드리기 전에 하이퍼바이저를 켜는 설정(Hyper-V, 가상 머신 플랫폼, Windows 하이퍼바이저 플랫폼,
Windows 샌드박스, 메모리 무결성, Credential Guard)마다 권장 값(꺼짐)과 지금 값을 보여 주고 그대로 진행할지 묻는다(`[Y/n]`, Enter는
진행). 아래 두 가지로 이 상태에서도 끝까지 가므로 진행을 기본으로 둔다. 다만 느리고(강의 4노드 15~18분, 꺼진 PC 약 13분) 끄면 원래
속도로 돌므로 어느 설정이 켰는지 보여 주어 수강생이 고를 수 있게 한다. WSL2와 Docker Desktop을 쓰는 수강생은 가상 머신 플랫폼을 끌
수 없다. 설정은 하이퍼바이저가 켜져 있을 때만 PowerShell로 읽는다(Windows 기능은 `Win32_OptionalFeature`, 메모리 무결성과 Credential
Guard는 `DeviceGuard\Scenarios` 레지스트리. 관리자 권한 없이 약 1.5초). 켜진 설정을 찾지 못하면 bcdedit의 `hypervisorlaunchtype`
같은 다른 설정일 수 있다고 알린다. 입력이 터미널이 아니면(스크립트에서 실행) 묻지 않고 진행한다. 안내는 apt, terraform처럼 표(설정, 지금, 권장)와 "그대로 진행하면", "권장 상태로 바꾸려면"
절을 빈 줄로 나누고 질문은 빈 줄 뒤에 따로 둔다. 줄은 80칸(한글 2칸) 안으로 두고 시험으로 확인한다. `up`이 끝날 때의 reboot 안내도
Homebrew의 Caveats처럼 "==> Note"로 따로 보여 주고 실행할 명령을 들여쓴 줄로 보여 준다(0.1.2).

이때 VirtualBox 7.2.8은 APIC를 직접 흉내 내고(VBox.log의 `APIC emulation mode: VirtualBox`, x2APIC 없음) CPU 사이 인터럽트(IPI)가
제때 전달되지 않는 때가 있다. 그러면 CPU가 여러 개인 VM에서 두 가지가 생긴다(Windows 10, i3-7100U에서 확인, 베이그런트도 같다).

- 부팅이 initramfs(`Loading essential drivers`)에서 멈춘다. CPU 2개는 절반쯤 멈췄고 15분을 기다려도 풀리지 않았다. CPU 1개는
  멈추지 않았다.
- 부팅된 뒤에도 CPU가 모두 바쁘면 게스트가 몇 분씩 멈췄다가 다시 돈다(약 4분, 9분). 게스트 커널은 RCU stall을 남기고 멈춘 CPU는
  `default_send_IPI_single_phys`에서 IPI 전송이 끝나기를 기다리고 있었다. 그동안 sshd가 응답하지 못해 프로비저닝 SSH 연결이
  끊긴다. 베이그런트(net-ssh)는 응답 없는 시간이 약 15~20초면 끊고(`connect_timeout` 15초의 `timeout waiting for next packet`,
  5초마다 보내는 keepalive를 3번 넘게 놓치면 `Timeout, server not responding`) k8slab은 약 2분이면 끊었다.

그래서 하이퍼바이저가 켜져 있으면 두 가지를 다르게 한다.

1. CPU가 2개 이상인 노드는 부팅할 때마다 CPU 핫플러그를 켜고 CPU 0번만 꽂은 채 부팅한다(`--cpu-hotplug on`, `--unplug-cpu`).
   SSH 로그인이 되면 `controlvm plugcpu`로 나머지 CPU를 꽂고 게스트에서 켠 뒤(box의 Ubuntu는 꽂힌 CPU를 스스로 켜지 않는다)
   켜진 CPU가 모두인지 확인하고 넘어간다. `kubeadm`이 컨트롤 플레인에 CPU 2개를 요구하므로 프로비저닝 전에 늘린다. `plugcpu`는
   설정 파일에 남으므로 다음 부팅 전에 다시 뺀다. 이미 빠진 CPU를 빼면 VirtualBox가 오류를 내므로 CPU마다 따로 빼고 오류는
   넘어간다. 하이퍼바이저를 끈 PC에서 핫플러그가 켜진 VM을 부팅할 때는 CPU를 모두 꽂고 핫플러그를 끈다(핫플러그 상태는
   `showvminfo`에 나오지 않아 VM 설정 파일에서 읽는다).
2. 프로비저닝 SSH 연결의 keepalive 허용 횟수를 8번(약 2분)에서 60번(약 15분)으로 늘린다. 부팅된 뒤의 멈춤은 풀리므로 끊지 않고
   기다린다.

게스트가 스스로 재부팅하면(`reboot`) 꽂힌 CPU가 그대로라 CPU 여러 개로 부팅한다. 이때 리셋 직후 VM 프로세스가 죽거나 다시 부팅하다
멈췄고, 멈춘 VM 프로세스는 강제로도 끝나지 않아 PC를 다시 시작해야 했다(2번 중 2번). 실습 스크립트에는 재부팅이 없으므로 막지 않고
VM 안에서 reboot하지 말고 `halt`, `up`을 쓰도록 안내한다. 수강생이 README나 변경 기록을 읽지 않아도 보도록 `up`이 끝날 때 CPU를
늘린 노드 이름과 함께 알린다(실습을 시작하기 직전이라 시작 때의 확인 질문보다 눈에 띈다).

SSH 로그인을 기다리는 동안 VM이 꺼졌는지 `showvminfo`로 본다. 꺼짐, 중단, 저장됨, gurumeditation을 읽었을 때만 멈추고 조회 실패와 그
밖의 상태는 다음 확인에서 다시 묻는다. 하이퍼바이저가 켜진 PC에서 부팅 22초 만에 실행 중인 워커를 두고 "VM이 꺼졌습니다"로 멈춘 일이
1번 있었다. 1초마다 `showvminfo`를 따로 실행해 보니 VM을 시작한 직후 몇 초 동안 "An unexpected process has tried to lock the
machine ... while only the process started by LaunchVMProcess is allowed"나 "The object is not ready"(둘 다 E_ACCESSDENIED)로
실패했다(4노드 `up` 3번에서 VM 시작마다 1~4번, 상태가 이미 `running`일 때도). 멈출 때는 읽은 상태를 오류에 붙인다.
