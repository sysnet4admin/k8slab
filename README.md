# k8slab

강의와 책의 Vagrantfile을 그대로 읽어 VirtualBox에 쿠버네티스 실습 환경을 만드는 도구입니다. 베이그런트(Vagrant) 없이
실행 파일 하나로 동작하고 Windows와 macOS를 지원합니다.

```bash
k8slab up        # vagrant up과 같은 일
k8slab halt
k8slab destroy
```

## 설치

VirtualBox 7.1 이상이 필요합니다. 베이그런트는 없어도 됩니다. 터미널에서 아래 명령 1줄을 실행합니다.

```bash
# macOS(터미널)
curl -fsSL https://k8slab.kuberneteslab.dev/install.sh | sh
```

```powershell
# Windows(PowerShell)
irm https://k8slab.kuberneteslab.dev/install.ps1 | iex
```

실행 파일을 `~/.k8slab/bin`(Windows는 `%USERPROFILE%\.k8slab\bin`)에 두고 PATH에 더합니다. 관리자 권한은 필요 없습니다. 새 터미널을
열면 `k8slab`을 사용할 수 있습니다. 같은 명령을 다시 실행하면 최신 버전으로 바뀝니다. 버전을 정하려면 `K8SLAB_VERSION`을 지정합니다.

```bash
curl -fsSL https://k8slab.kuberneteslab.dev/install.sh | K8SLAB_VERSION=v0.1.0 sh
```

```powershell
$env:K8SLAB_VERSION = 'v0.1.0'; irm https://k8slab.kuberneteslab.dev/install.ps1 | iex
```

지우려면 `~/.k8slab/bin` 폴더를 지우고 PATH에서 뺍니다. macOS는 `~/.zshrc`에서 `# k8slab`로 끝나는 줄을, Windows는 사용자 환경
변수 Path의 그 폴더를 지웁니다. `~/.k8slab/boxes`에는 받은 box(약 1 GB)가 있습니다.

### 직접 받기

[Releases](https://github.com/sysnet4admin/k8slab/releases)에서 운영체제에 맞는 파일을 받아 풀고 실행 파일이 있는 폴더를 PATH에
더해도 됩니다.

| 운영체제 | 파일 | 실행 파일 |
|---|---|---|
| Windows | `k8slab-x86_64-pc-windows-msvc.zip` | `k8slab.exe` |
| macOS(Apple Silicon) | `k8slab-aarch64-apple-darwin.tar.gz` | `k8slab` |
| macOS(Intel) | `k8slab-x86_64-apple-darwin.tar.gz` | `k8slab` |

실행 파일에는 코드 서명이 없습니다. 위 설치 명령으로 받으면 운영체제가 막지 않지만 브라우저로 받은 실행 파일은 처음 실행할 때
막힐 수 있습니다. 그때는 아래처럼 풉니다.

- Windows: 탐색기에서 실행하면 SmartScreen이 "Windows의 PC 보호" 창을 띄웁니다. "추가 정보"를 누른 뒤 "실행"을 누릅니다.
  PowerShell에서 실행하면 이 창 없이 실행됩니다. `Unblock-File <폴더>\k8slab.exe`로 표시를 지울 수도 있습니다.
- macOS: Finder에서 열 때와 터미널에서 실행할 때 모두 Apple이 악성 코드가 없는지 확인할 수 없다는 창("“k8slab” Not Opened")이
  뜨고, 터미널의 명령은 창을 닫을 때까지 멈춥니다. "완료(Done)"를 눌러 창을 닫고(휴지통으로 옮기지 않습니다) 터미널에서
  `xattr -d com.apple.quarantine <폴더>/k8slab`을 실행한 뒤 다시 실행합니다.

### Windows에서 처음 실행할 때

- 처음 `k8slab up`을 실행하면 VirtualBox가 호스트 전용 어댑터를 만들면서 "이 앱이 디바이스를 변경할 수 있도록 허용하시겠어요?"
  (VirtualBox Interface, Oracle America, Inc.) 창을 2번 띄웁니다. 어댑터를 만들 때와 IP를 정할 때입니다. 두 번 모두 "예"를
  누릅니다. 어댑터는 남아 있으므로 다음부터는 뜨지 않습니다.
- Hyper-V, 가상 머신 플랫폼(WSL2), Windows 하이퍼바이저 플랫폼, 메모리 무결성 중 하나라도 켜져 있으면 Windows 하이퍼바이저가
  돌고 VirtualBox는 Hyper-V를 거쳐 VM을 실행합니다. 이때 VM이 느리고 부팅이나 프로비저닝 도중 몇 분씩 멈출 수 있습니다.
  k8slab은 이 상태를 알아내 부팅 전에 설정마다 권장 값(꺼짐)과 지금 값을 보여 주고 그대로 진행할지 묻습니다(Enter는 진행).
  그대로 진행하면 CPU가 여러 개인 VM은 CPU 1개로 부팅한 뒤 늘리고 프로비저닝 연결을 15분까지 기다립니다. 권장 상태로 바꾸려면
  "Windows 기능 켜기/끄기"에서 Hyper-V, 가상 머신 플랫폼, Windows 하이퍼바이저 플랫폼의 체크를 해제하고(메모리 무결성은
  Windows 보안 > 장치 보안 > 코어 격리에서 끕니다) PC를 다시 시작합니다. WSL2와 Docker Desktop은 가상 머신 플랫폼이 있어야
  동작합니다. 이 상태에서는 CPU가 2개 이상인 VM 안에서 `reboot`하지 말고 `k8slab halt` 뒤 `k8slab up`을 사용하세요. VM이 다시
  부팅하다 멈추거나 VirtualBox의 VM 프로세스가 끝나 버립니다.

## 명령

실습 폴더(k8slabfile이나 Vagrantfile이 있는 폴더)에서 실행합니다. 명령과 옵션은 베이그런트와 같습니다. `vagrant`를 `k8slab`으로
바꾸면 됩니다.

```bash
k8slab up [이름...] [--no-provision]      # VM을 만들어 부팅하고 처음 1번 프로비저닝합니다
k8slab status [이름...]                   # VM 상태를 보여 줍니다
k8slab ssh <이름> [-c "명령"]             # VM에 접속하거나 명령 1개를 실행합니다
k8slab halt [이름...] [-f]                # VM을 종료합니다
k8slab destroy [이름...] [-f]             # VM과 디스크를 지웁니다
k8slab snapshot save [이름] <스냅숏> [-f]
k8slab snapshot restore [이름] <스냅숏> [--no-provision] [--no-start]
k8slab snapshot list [이름...]
k8slab convert            # 이 폴더의 Vagrantfile을 k8slabfile로 바꿉니다
k8slab convert --check    # k8slabfile과 Vagrantfile이 같은 실습 환경을 만드는지 확인합니다
k8slab plan -f Vagrantfile --arch arm64   # Vagrantfile 해석 결과를 JSON으로 보여 줍니다(해석기 확인용)
```

베이그런트와의 차이점은 다음과 같습니다.

- `ssh`는 베이그런트처럼 컴퓨터에 설치된 `ssh` 클라이언트를 실행합니다. macOS와 Windows 10 이상에는 들어 있습니다. 처음 실행할 때
  `~/.k8slab/ssh/`에 k8slab의 키를 만들고 VM에 넣습니다. 입력할 것은 없습니다.
- `upload`는 없습니다. 파일은 `scp -P <SSH 포트> 파일 vagrant@127.0.0.1:`(비밀번호 `vagrant`)로 올립니다. macOS에서는
  `k8slab ssh <이름> -c "cat > ~/파일" < 파일`도 됩니다(Windows PowerShell은 `<`를 받지 않습니다).
- 공유 폴더(`/vagrant`)를 만들지 않습니다.
- `destroy`는 호스트 전용 네트워크를 지우지 않습니다. 대역이 같은 네트워크를 다시 사용하므로 쌓이지 않습니다. 지우려면 VirtualBox의
  네트워크 관리자에서 지우거나 아래 명령을 실행합니다.

  ```bash
  VBoxManage list hostonlynets                         # macOS: 목록
  VBoxManage hostonlynet remove --name k8slab-192.168.1
  VBoxManage list hostonlyifs                          # Windows: 목록
  VBoxManage hostonlyif remove "VirtualBox Host-Only Ethernet Adapter #2"
  ```

강의 저장소 4개, 『요즘 개발자를 위한 쿠버네티스/도커』(2판) 저장소, `sysnet4admin/Research` 저장소에서 Ubuntu box를
사용하는 Vagrantfile 45개를 모두 베이그런트와 같게 읽는지 시험합니다. 시험의 정답은 Vagrantfile을 실제 Ruby로 실행해서 만듭니다(`tools/oracle.rb`).
45개 모두 k8slabfile로 바꿀 수 있는지도 시험합니다.

## k8slabfile

k8slab의 설정 파일입니다. 실습 폴더마다 `k8slabfile` 1개를 두고 TOML 문법으로 작성합니다. 같은 폴더에 Vagrantfile도 있으면
k8slabfile을 먼저 읽습니다.

프로그램이 아니라 데이터 파일입니다. 자주 바꾸는 값(워커 수, 버전 등)을 맨 위 `[vars]`에 모아 두고 VM은 `키 = 값`으로 적습니다.
`[vars]`의 값을 바꾸면 그 값을 참조하는 VM 설정이 따라 바뀝니다.

```toml
[vars]
N = 3                                    # 워커 수
k8s_V = "1.35.0-1.1"                     # Kubernetes
ctrd_V = "2.2.2-1~ubuntu.24.04~noble"    # Containerd

[lab]
box = "sysnet4admin/Ubuntu-k8s"
box_url = "https://box.kuberneteslab.dev/sysnet4admin/Ubuntu-k8s"
group = "/k8s-U{k8s_V[0..5]}-ctrd-{ctrd_V[0..2]}(github_SysNet4Admin)"

[[node]]
name = "cp-k8s-{k8s_V[0..5]}"
vm_name = "cp-k8s-{k8s_V[0..5]}(github_SysNet4Admin)"
hostname = "cp-k8s"
cpus = 2
memory = 2048
ip = "192.168.1.10"
ssh_port = 60010
provision = [
  { script = "k8s_env_build.sh", args = ["{N}", "{k8s_V[0..3]}"] },
  { script = "k8s_pkg_cfg.sh", args = ["{k8s_V}", "{ctrd_V}", "CP"] },
  { script = "controlplane_node.sh", args = ["{k8s_V[0..5]}"] },
]

[[node]]
count = "{N}"
name = "w{i}-k8s-{k8s_V[0..5]}"
vm_name = "w{i}-k8s-{k8s_V[0..5]}(github_SysNet4Admin)"
hostname = "w{i}-k8s"
cpus = 1
memory = 1024
ip = "192.168.1.10{i}"
ssh_port = "6010{i}"
provision = [
  { script = "k8s_env_build.sh", args = ["{N}", "{k8s_V[0..3]}"] },
  { script = "k8s_pkg_cfg.sh", args = ["{k8s_V}", "{ctrd_V}", "W"] },
  { script = "worker_nodes.sh" },
]
```

### 값 참조

문자열 안에서 사용할 수 있는 것은 3가지뿐입니다. 조건문, 반복문, 계산은 없습니다.

| 표기 | 뜻 |
|---|---|
| `{이름}` | `[vars]`의 값 |
| `{이름[a..b]}` | 문자열 값의 a번째부터 b번째 글자까지(0부터 셉니다). `"1.35.0-1.1"`에서 `[0..5]`는 `1.35.0`, `[0..3]`은 `1.35`입니다 |
| `{i}` | `count`가 있는 `[[node]]`에서 몇 번째 VM인지(1부터) |

`[vars]`의 값은 정수와 문자열만 둡니다. 이름은 영문, 숫자, `_`로 작성하고 `i`는 사용할 수 없습니다. 문자열 안의 `{`는 항상 값 참조의
시작으로 읽습니다.

### 키

`[lab]`에는 모든 VM에 공통인 값을 작성합니다.

| 키 | 뜻 |
|---|---|
| `box` | box 이름(필수). 지금은 `sysnet4admin/Ubuntu-k8s`만 지원합니다 |
| `box_url` | box를 받는 주소 |
| `box_version` | box 버전. 없으면 최신 버전입니다 |
| `group` | VirtualBox 그룹. `/`로 시작합니다 |

`[[node]]` 1개가 VM 1대입니다. `count`가 있으면 같은 설정으로 VM을 그 수만큼 만듭니다. 적힌 순서대로 만들고 프로비저닝합니다.

| 키 | 뜻 |
|---|---|
| `count` | 만들 VM 수. 숫자나 `"{N}"`처럼 값을 참조하는 문자열 |
| `name` | k8slab 명령에서 부르는 이름(필수) |
| `vm_name` | VirtualBox에 보이는 VM 이름 |
| `hostname` | 게스트의 호스트 이름 |
| `cpus`, `memory` | CPU 개수와 메모리(MB). 없으면 box의 기본값을 사용합니다 |
| `ip` | 호스트 전용 네트워크의 고정 IP |
| `ssh_port` | 게스트 22번으로 연결되는 호스트 포트. 없으면 2222번부터 빈 포트를 찾습니다. 다른 프로그램이 사용하고 있으면 빈 포트로 바꾸고 알립니다 |
| `provision` | 프로비저닝 목록. 적힌 순서대로 실행합니다 |

숫자 칸(`count`, `cpus`, `memory`, `ssh_port`)에 `"6010{i}"`처럼 문자열을 지정하면 값을 넣은 뒤 숫자로 읽습니다.

`provision` 항목은 3가지입니다. 경로는 k8slabfile이 있는 폴더를 기준으로 합니다.

- `{ script = "파일", args = [...], env = { 이름 = "값" } }`: 셸 스크립트를 root로 실행합니다. `args`와 `env`는 없어도 됩니다
- `{ inline = "명령" }`: 셸 명령을 root로 실행합니다
- `{ copy = "파일", to = "게스트 경로" }`: 파일을 게스트로 복사합니다

모르는 키가 있으면 오타일 수 있으므로 오류로 알립니다.

### Vagrantfile에서 옮기기

`k8slab convert`는 폴더의 Vagrantfile을 읽어 같은 폴더에 k8slabfile을 작성합니다. Vagrantfile의 변수는 같은 이름으로 `[vars]`에
옮기고 주석도 함께 옮깁니다. 이미 k8slabfile이 있으면 `--force`를 붙여야 덮어씁니다. 덮어쓰면 직접 수정한 내용이 사라집니다.

- `(1..N).each`처럼 define 1개를 반복하는 것은 `count`로 옮깁니다
- 배열 반복, 중첩 반복, 반복 안에 `if i == 4` 같은 조건이 있는 반복은 VM을 하나씩 펼쳐 적습니다. 이 반복에 사용한 변수는
  `[vars]`에 두지 않고 값을 직접 적습니다. `[vars]`에 두면 값을 바꿔도 VM 수가 따라 바뀌지 않기 때문입니다
- `if ARCH == "arm64"`처럼 아키텍처에 따라 VMware 설정과 VirtualBox 설정으로 나누어지는 부분은 VirtualBox 쪽을 사용합니다.
  k8slab은 아키텍처와 관계없이 VirtualBox를 사용합니다
- 옮길 수 없는 설정(공유 폴더, SSH 외의 포트 포워딩, `--groups` 외의 `customize`, `config.ssh`, `define`의 옵션 등)이 있으면
  옮기지 않고 오류로 알립니다. 옮기지 못한 주석은 알림으로 보여 줍니다

옮긴 결과는 다시 읽어 Vagrantfile을 실행한 결과와 같은지 확인한 뒤에 작성합니다.

`k8slab convert --check`는 파일을 작성하지 않고 k8slabfile과 Vagrantfile이 같은 실습 환경을 만드는지 비교합니다. 주석이나 키 순서는
비교하지 않고 VM 설정과 프로비저닝 순서를 비교합니다. 같으면 0, 다르면 1, 읽거나 바꾸지 못하면 2로 끝나므로 CI에서 사용할 수 있습니다.
`config.ssh` 같은 설정과 `define`의 옵션(`autostart` 등)은 비교하지 않습니다. 이런 설정이 있는 Vagrantfile은 `convert`가 오류로
알립니다.

## box

실습 VM은 `sysnet4admin/Ubuntu-k8s` box를 사용합니다. 처음 `up`할 때 `https://box.kuberneteslab.dev`에서 호스트에 맞는 box(amd64나
arm64, 약 1 GB)를 받아 `~/.k8slab/boxes/`에 둡니다. 베이그런트로 받아 둔 box가 있으면 다시 받지 않고 그 box를 사용합니다.

## 지원 범위

- box: `sysnet4admin/Ubuntu-k8s`
- 하이퍼바이저: VirtualBox 7.1 이상
- 호스트: Windows, macOS(Apple Silicon, Intel)
