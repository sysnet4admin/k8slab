# k8slab

[English](README.en.md)

강의와 책의 Vagrantfile을 그대로 읽어 VirtualBox에 쿠버네티스 실습 환경을 만드는 도구입니다. 베이그런트(Vagrant) 없이
실행 파일 하나로 동작하고 Windows와 macOS를 지원합니다. 설정 파일이 없는 폴더에서 실행하면 확인된 최신 버전으로 쿠버네티스 4노드
실습을 만듭니다(아래 "기본 실습").

```bash
k8slab up        # vagrant up과 같은 일. 설정 파일이 없는 폴더에서는 기본 실습을 만듭니다
k8slab halt
k8slab destroy
```

k8slab의 출력(진행 화면, 안내, 오류, `--help`)은 영어입니다. 자주 보는 안내는 이 문서에 한국어로 풀어 두었습니다.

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

- Windows Terminal을 권합니다. Windows 10의 PowerShell 창과 명령 프롬프트 창에서도 동작합니다. 이 두 창은 안쪽을 클릭하면 글을
  선택하는 상태가 되어 실행 중인 프로그램이 멈추는데, k8slab은 `up`, `halt`, `snapshot restore`가 도는 동안 이 기능을 꺼 두고
  끝나면 되돌립니다(0.2.4부터). 그동안에는 마우스로 글자를 선택할 수 없습니다. 창 제목 맨 앞에 "선택"이 붙어 있으면 Esc를 눌러
  풉니다.
- 처음 `k8slab up`을 실행하면 VirtualBox가 호스트 전용 어댑터를 만들면서 "이 앱이 디바이스를 변경할 수 있도록 허용하시겠어요?"
  (VirtualBox Interface, Oracle America, Inc.) 창을 2번 띄웁니다. 어댑터를 만들 때와 IP를 정할 때입니다. 두 번 모두 "예"를
  누릅니다. 어댑터는 남아 있으므로 다음부터는 뜨지 않습니다.
- Hyper-V, 가상 머신 플랫폼(WSL2), Windows 하이퍼바이저 플랫폼, 메모리 무결성 중 하나라도 켜져 있으면 Windows 하이퍼바이저가
  돌고 VirtualBox는 Hyper-V를 거쳐 VM을 실행합니다. 이때 VM이 느리고 부팅이나 프로비저닝 도중 몇 분씩 멈출 수 있습니다.
  k8slab은 이 상태를 알아내 부팅 전에 `==> Check: Windows hypervisor is on` 아래에 설정마다 지금 값(Current)과 권장 값
  (Recommended, Off)을 보여 주고 그대로 진행할지 묻습니다(`Continue anyway? [Y/n]`, Enter는 진행). 그대로 진행하면 CPU가 여러
  개인 VM은 CPU 1개로 부팅한 뒤 늘리고 프로비저닝 연결을 15분까지 기다립니다. 권장 상태로 바꾸려면 `optionalfeatures`를 실행해
  "Windows 기능 켜기/끄기" 창을 열고 Hyper-V, 가상 머신 플랫폼, Windows 하이퍼바이저 플랫폼의 체크를 해제한 뒤(메모리 무결성은
  `start windowsdefender://coreisolation`으로 여는 코어 격리 화면에서 끕니다) PC를 다시 시작합니다. WSL2와 Docker Desktop은 가상 머신 플랫폼이 있어야
  동작합니다. 이 상태에서는 CPU가 2개 이상인 VM 안에서 `reboot`하지 말고 `k8slab halt` 뒤 `k8slab up`을 사용하세요. VM이 다시
  부팅하다 멈추거나 VirtualBox의 VM 프로세스가 끝나 버립니다.

## 명령

실습 폴더(k8slabfile이나 Vagrantfile이 있는 폴더)에서 실행합니다. 명령과 옵션은 베이그런트와 같습니다. `vagrant`를 `k8slab`으로
바꾸면 됩니다. 설정 파일이 없는 폴더에서 `up`하면 아래 "기본 실습"을 만듭니다.

```bash
k8slab up [이름...] [--no-provision]      # VM을 만들어 부팅하고 처음 1번 프로비저닝합니다
k8slab status [이름...]                   # VM 상태를 보여 줍니다
k8slab ssh <이름> [-c "명령"]             # VM에 접속하거나 명령 1개를 실행합니다
k8slab halt [이름...] [-f]                # VM을 종료합니다
k8slab destroy [이름...] [-f]             # VM과 디스크를 지웁니다
k8slab snapshot save [이름] <스냅샷> [-f]
k8slab snapshot restore [이름] <스냅샷> [--no-provision] [--no-start]
k8slab snapshot list [이름...]
k8slab up cks             # 빈 폴더에서 시험용 실습(cks, ckad, cka)을 만들어 시작합니다(0.3.0부터)
k8slab init [실습]        # 기본 실습(또는 cks, ckad, cka)의 k8slabfile과 스크립트만 만듭니다
k8slab up --update        # 기본 실습과 시험용 실습 폴더의 파일을 확인된 최신 구성으로 바꾼 뒤 만듭니다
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

### `up` 화면

터미널에서 `up`하면 끝난 단계는 걸린 시간과 함께 1줄로 남습니다. 맨 아래에는 지금 단계와 그 출력의 마지막 3줄, 남은 단계, 전체
진행률과 남은 시간이 계속 바뀝니다. 스크립트의 출력이 많아도 화면에는 이 정도만 남습니다.

```text
k8slab up: Default lab (Kubernetes 1.37), 4 nodes
 ✓         Prepare base VM                      0s
 ✓ cp-k8s  Create and boot VM                   18s
 ✓ cp-k8s  Set up base environment              0s
 ✓ cp-k8s  Install Kubernetes and containerd    32s
 \ cp-k8s  Initialize control plane and Calico  0:21
     [bootstrap-token] Creating the "cluster-info" ConfigMap in the "kube-p
     [kubelet-finalize] Updating "/etc/kubernetes/kubelet.conf" to point to
     [addons] Applied essential addon: CoreDNS
 · cp-k8s  Add MetalLB, Gateway, NFS and more
 · w1-k8s  Waiting (4 steps)    usually 1m
 · w2-k8s  Waiting (4 steps)    usually 1m
 · w3-k8s  Waiting (4 steps)    usually 1m
 [#####---------------] 25%   1:14 elapsed, about 4m left
```

- 스크립트의 전체 출력은 실습 폴더의 `.k8slab/logs/up-<시각>.log`에 남습니다(최근 20개). 실패하면 그 단계의 마지막 출력 40줄과 로그
  파일 위치를 보여 줍니다.
- 남은 시간은 그 컴퓨터에서 단계마다 걸린 시간(`~/.k8slab/timings.json`)으로 어림합니다. 처음 실행하는 실습은 k8slabfile에 적힌
  `secs`를 사용하고 그것도 없으면 지난 시간과 단계 수만 보여 줍니다.
- 출력을 파일이나 다른 프로그램으로 보내면 지금까지처럼 모든 줄을 그대로 남깁니다. 터미널에서도 이렇게 보려면
  `K8SLAB_PROGRESS=plain`을 지정합니다.
- Windows Terminal과 VS Code 터미널이 아니면 `✓`, `✗` 대신 `+`, `x`로 보여 줍니다.
- 지난 줄은 창을 위로 올려 봅니다. Windows 10의 PowerShell 창과 명령 프롬프트 창에서는 올려 둔 동안 화면이 바뀌지 않고, 단계가
  끝나면 아래로 돌아옵니다.
- 노드 차례가 되면 다음 노드의 VM도 미리 부팅해 둡니다. 그래서 `k8slab status`에 아직 차례가 아닌 노드가 `running`으로 보일 수
  있습니다. Windows 하이퍼바이저가 켜진 PC에서는 미리 부팅하지 않습니다.
- `up` 도중 Ctrl-C로 멈췄거나 스크립트가 실패했으면 원인을 해결한 뒤 `k8slab up`을 다시 실행합니다. 프로비저닝을 끝내지 못한
  노드는 VM을 지우고 새로 만들어 처음부터 하고, 끝난 노드는 그대로 둡니다(0.2.2부터).

### 자주 보는 안내와 오류

| 출력 | 뜻과 할 일 |
|---|---|
| `==> Check: Windows hypervisor is on` | Windows 하이퍼바이저가 켜져 있습니다. 위 "Windows에서 처음 실행할 때"를 보세요. Enter를 누르면 그대로 진행합니다 |
| `==> A newer verified configuration is available` | 기본 실습에 확인된 최신 구성이 나왔습니다. 아래 "버전 관리"를 보세요 |
| `==> Widened host-only network vagrantnet-vbox1 to 192.168.1.1-192.168.1.254` | 베이그런트나 이전 k8slab이 만든 호스트 전용 네트워크의 DHCP 범위가 비어 있어 넓혔습니다. macOS 27.3은 이런 망을 띄우지 않습니다. 베이그런트도 넓힌 망을 그대로 사용합니다 |
| `Note: Another program is using SSH port 60010 for cp-k8s, so k8slab uses 2200 instead.` | 다른 프로그램이 그 포트를 사용하고 있어 다른 포트로 바꿨습니다. SSH 클라이언트로 접속할 때는 바뀐 포트를 사용합니다 |
| `Could not log in over SSH (127.0.0.1:60010) within 5m: ...` | VM이 부팅하지 못했습니다. VirtualBox 관리자에서 그 VM의 화면을 보고, `k8slab halt -f` 뒤 `k8slab up`으로 다시 시작합니다 |
| `Guest command failed with exit code 1:` | 프로비저닝 스크립트가 실패했습니다. 화면의 마지막 출력과 `Full output:`에 나온 로그 파일을 봅니다. 원인을 해결한 뒤 `k8slab up`을 다시 실행합니다. 실패한 노드는 새로 만들어 처음부터 합니다 |
| ``cp-k8s: VM not found (not created). Run `k8slab up` first.`` | 이 폴더에서 아직 VM을 만들지 않았습니다 |
| `No k8slabfile or Vagrantfile in <폴더>. Run this command in a lab folder.` | 실습 폴더가 아닌 곳에서 실행했습니다. 실습 폴더로 이동해 다시 실행합니다 |
| `==> Note` | `up`이 끝날 때 알아 둘 점입니다. 하이퍼바이저가 켜진 PC에서 VM 안의 `reboot` 대신 `k8slab halt`, `k8slab up`을 사용하라는 안내입니다 |

강의 저장소 4개, 『요즘 개발자를 위한 쿠버네티스/도커』(2판) 저장소, `sysnet4admin/Research` 저장소에서 Ubuntu box를
사용하는 Vagrantfile 45개를 모두 베이그런트와 같게 읽는지 시험합니다. 시험의 정답은 Vagrantfile을 실제 Ruby로 실행해서 만듭니다(`tools/oracle.rb`).
45개 모두 k8slabfile로 바꿀 수 있는지도 시험합니다.

## 기본 실습

강의 저장소 없이 쿠버네티스를 사용해 보려면 빈 폴더에서 `k8slab up`을 실행합니다. 설정 파일(k8slabfile, Vagrantfile)이 없는
폴더에서 `k8slab up`이나 `k8slab up default`를 실행하면 아래 내용을 보여 주고 만들지 묻습니다. `y`를 입력하면 그 폴더에
k8slabfile과 스크립트를 만들고 바로 `up`합니다. Enter는 아니오입니다.

```text
==> Default lab (Kubernetes 1.37)

    N = 3                  # Number of workers
    k8s_minor = "1.37"     # Kubernetes (latest patch at install time)
    ctrd_minor = "2.4"     # containerd (latest patch at install time)
    calico_V = "3.33.1"    # Calico
    metallb_V = "0.16.2"   # MetalLB
    gwapi_V = "1.7.0"      # Gateway API (version NGINX Gateway Fabric needs)
    ngf_V = "2.9.2"        # NGINX Gateway Fabric
    metrics_V = "0.9.2"    # Metrics Server
    csi_nfs_V = "4.13.6"   # csi-driver-nfs
    helm_V = "4.3.3"       # Helm

    The lab creates 4 VMs and uses 10 GB of memory.
    IP: 192.168.1.10, 192.168.1.101, 192.168.1.102, 192.168.1.103
    The lecture labs and other k8slab labs use the same IPs. Run one at a time.

    The files go in this folder.

Create and start the lab? [y/N]
```

컨트롤 플레인 1대(CPU 2개, 메모리 4 GB)와 워커 3대(CPU 1개, 메모리 2 GB)를 만듭니다. box를 받아 둔 상태에서 4노드
전체가 Apple Silicon Mac(M2)에서는 약 2분 30초, Windows PC(Core i3-7100U)에서는 약 8분 걸렸습니다. 같은 Windows PC에서 Windows
하이퍼바이저가 켜져 있으면 약 17분입니다. 패키지와 이미지를 받는 시간이 들어 있어 네트워크에 따라 달라집니다. 컨트롤 플레인이
끝나면 워커를 기다리는 동안 먼저 접속할 수 있다고 알려 줍니다.

| 구성 요소 | 내용 |
|---|---|
| 쿠버네티스, containerd | 마이너 버전만 정해 두고 설치할 때 그 마이너의 가장 높은 패치를 받습니다 |
| Docker Hub 이미지 | containerd가 Google의 미러(`mirror.gcr.io`)에서 먼저 받습니다. 미러에서 받지 못하면 Docker Hub에서 받습니다. 이유는 아래 "Docker Hub 이미지"에 있습니다 |
| Calico | 파드 네트워크(172.16.0.0/16) |
| MetalLB | LoadBalancer 서비스에 192.168.1.11~192.168.1.99의 IP를 줍니다. 이 컴퓨터에서 그 IP로 바로 접속합니다 |
| Gateway API, NGINX Gateway Fabric | `default` 네임스페이스에 Gateway `nginx-gateway`(HTTP 80번)가 있습니다 |
| NFS, csi-driver-nfs | 기본 StorageClass `managed-nfs-storage`. 컨트롤 플레인의 `/nfs_shared/dynamic-vol`에 저장합니다 |
| Metrics Server | `kubectl top`을 사용할 수 있습니다 |
| Helm | 컨트롤 플레인에 설치합니다 |

```bash
k8slab ssh cp-k8s      # 컨트롤 플레인에 접속합니다
sudo -i                # root로 바꾸면 kubectl, helm과 별칭 k를 사용할 수 있습니다
kubectl get nodes
```

`k8slab` 명령은 실습 폴더에서 실행해야 합니다. 새 터미널을 열었으면 그 폴더로 먼저 이동합니다(홈 폴더에서 만들었으면
`cd k8slab-default`).

SSH 클라이언트로는 `127.0.0.1:60010`(워커는 60101~60103)에 vagrant 사용자(비밀번호 `vagrant`)로 접속합니다.

### Docker Hub 이미지

Docker Hub는 로그인하지 않으면 IP 주소마다 1시간에 100번까지만 이미지를 받을 수 있습니다. 강의실처럼 여러 명이 IP 주소 1개를
함께 사용하면 이 한도를 넘기 쉽습니다. 한도를 넘으면 파드가 `ErrImagePull`(429 Too Many Requests)로 실패합니다. 그래서 실습의
containerd는 Docker Hub 이미지를 `mirror.gcr.io`에서 먼저 찾습니다. 미러에서 받은 것은 한도에 포함되지 않습니다. `nginx` 같은 이미지
이름은 그대로 사용합니다.

- Docker Hub에서만 받으려면 노드마다 `/etc/containerd/certs.d/docker.io/hosts.toml`을 지웁니다.
- ckad 실습의 Podman과 cks 실습의 도커는 이 설정을 사용하지 않고 Docker Hub에서 받습니다.
- 이미 만든 실습 폴더에는 저절로 적용되지 않습니다. `k8slab destroy -f` 뒤 `k8slab up --update`를 실행하면 적용됩니다(0.3.5부터).

### 파일을 만드는 곳

- 빈 폴더이면 그 폴더에 만듭니다.
- 홈 폴더, 루트 폴더, 임시 폴더이거나 다른 파일이 있는 폴더(`.git`처럼 점으로 시작하는 것은 빼고 봅니다)이면 그 안에 새 폴더
  `k8slab-default`(있으면 `k8slab-default-2`, `k8slab-default-3`)를 만들어 둡니다. 끝나면 이동할 폴더를 알려 줍니다.
- 그 자리에 전에 만든 기본 실습이 있으면 새로 만들지 않고 그 실습을 시작할지 묻습니다. VM 이름이 같아 2개를 함께 둘 수 없기
  때문입니다.
- 입력이 터미널이 아니면 묻지 못하므로 만들지 않습니다. 스크립트에서는 `k8slab init` 뒤 `k8slab up`을 실행합니다.
- 이미 있는 파일은 덮어쓰지 않습니다.

### 워커 수나 버전 바꾸기

`k8slab init`은 k8slabfile과 스크립트만 만들고 VM은 만들지 않습니다. k8slabfile의 `[vars]`에서 워커 수(`N`)나 버전을 바꾼 뒤
`k8slab up`을 실행합니다. 이 값은 VM을 만들 때 적용되므로 이미 만든 실습은 `k8slab destroy -f` 뒤 `k8slab up`합니다. 버전을 바꾸면
확인하지 않은 조합이 됩니다.

### 버전 관리

k8slab은 기본 실습의 파일을 `https://k8slab.kuberneteslab.dev/labs/default/`(이 저장소의 `labs/default/`)에서 받습니다. 구성
요소에 신규 버전이 나오면 4노드로 확인한 뒤 이 파일을 올립니다. 그래서 k8slab을 다시 설치하지 않아도 새로 만드는 실습은 확인된 최신
구성이 됩니다. 받지 못하면 k8slab에 들어 있는 구성(그 k8slab 버전을 릴리스할 때의 것)을 사용하고 그렇다고 알려 줍니다.

이미 만든 실습의 파일은 저절로 바뀌지 않습니다. 그 폴더에서 VM을 새로 만들 때 확인된 최신 구성이 다르면 아래처럼 1번 묻습니다.
`n`이면 지금 구성으로 만들고 같은 구성으로는 다시 묻지 않습니다. 이미 있는 VM을 부팅할 때는 묻지 않습니다.

```text
==> A newer verified configuration is available

    Name        This lab   Latest
    k8s_minor   1.36       1.37
    calico_V    3.32.0     3.33.1

    Rebuilding updates the files in this folder and keeps the worker count (N).
    The current files are kept in .k8slab/backup-20261214-103430/.

Rebuild with the latest configuration? [y/N]
```

나중에 바꾸려면 `k8slab destroy -f` 뒤 `k8slab up --update`를 실행합니다. 이전 파일은 `.k8slab/backup-<시각>/`에 남습니다.

버전은 그대로이고 스크립트만 개선될 때도 있습니다. 스크립트를 직접 수정했을 수 있으므로 이때는 묻지 않습니다. `k8slab up --update`는
버전이 같아도 스크립트가 다르면 최신으로 바꾸고 바뀐 파일의 이름을 보여 줍니다(0.3.5부터).

## 시험용 실습

CKS, CKAD, CKA 시험을 연습할 클러스터입니다. 빈 폴더에서 아래 명령을 실행하면 기본 실습처럼 구성을 보여 주고 만들지 묻습니다.
시험 문제는 들어 있지 않고 환경만 만듭니다. k8slab 0.3.0부터 사용할 수 있습니다(`k8slab -v`로 버전을 확인합니다).

```bash
k8slab up cks      # CKS: VM 3대, 메모리 10 GB
k8slab up ckad     # CKAD: VM 3대, 메모리 8 GB
k8slab up cka      # CKA: VM 3대, 메모리 8 GB
```

쿠버네티스는 지금 시험의 버전(1.37)에 맞춥니다. 시험 버전이 바뀌면 VM으로 확인한 뒤 구성을 올립니다. 기본 실습, 강의 실습과
IP가 같으므로 한 번에 1개만 실행합니다. 다른 실습은 그 폴더에서 `k8slab halt`로 먼저 종료합니다.

시험을 아직 결제하지 않았으면 [할인 코드](https://promo.kuberneteslab.dev/ko/)를 확인해 보시기 바랍니다.

### cks

| 노드 | 크기 | 설치하는 것 |
|---|---|---|
| `cp-k8s` | CPU 2개, 메모리 4 GB | 컨트롤 플레인. Falco, kube-bench, Trivy, bom, kubesec, KubeLinter, etcdctl, etcdutl, istioctl, cilium, yq |
| `w1-k8s` | CPU 2개, 메모리 3 GB | Falco, kube-bench, 도커(Docker) |
| `w2-k8s` | CPU 2개, 메모리 3 GB | Falco, kube-bench. 쿠버네티스가 다른 노드보다 한 패치 낮습니다(노드 업그레이드 연습용) |

| 구성 요소 | 내용 |
|---|---|
| Cilium | 파드 네트워크(172.16.0.0/16). NetworkPolicy와 CiliumNetworkPolicy를 사용할 수 있습니다 |
| Istio | minimal 프로필(istiod만)입니다. 사이드카 주입과 PeerAuthentication을 연습합니다. istiod의 요청 자원은 CPU 100m, 메모리 256Mi로 낮췄습니다 |
| ingress-nginx, MetalLB | IngressClass `nginx`. 컨트롤러가 192.168.1.11~192.168.1.99의 IP를 받아 이 컴퓨터에서 바로 접속합니다 |
| Falco | 모든 노드에서 systemd 서비스 `falco-modern-bpf`로 실행합니다. 탐지 기록은 `journalctl -u falco-modern-bpf`로 봅니다 |
| AppArmor | Ubuntu에 들어 있는 것을 그대로 사용합니다(`aa-status`, `apparmor_parser`) |

- Apple Silicon Mac(M2)에서 box를 받아 둔 상태로 약 3분 걸렸습니다.
- Cilium 1.20 문서에 적힌 쿠버네티스 버전은 1.36까지입니다. 1.37과의 조합은 이 저장소에서 VM으로 확인했습니다(노드 사이 파드 통신,
  NetworkPolicy, CiliumNetworkPolicy).
- gVisor(runsc)와 Kata Containers는 설치하지 않습니다. RuntimeClass 문제를 연습하려면 직접 설치해야 합니다.
- 워커 수는 2대로 정해져 있습니다. 워커 2대의 구성이 서로 달라 `N`으로 늘리지 않습니다.

### ckad

기본 실습에서 워커를 2대로 줄이고 아래를 더한 구성입니다. Helm, Metrics Server, Gateway API, 기본 StorageClass는 기본 실습과
같습니다.

| 더한 것 | 내용 |
|---|---|
| ingress-nginx | IngressClass `nginx`. NGINX Gateway Fabric과 따로 LoadBalancer IP를 받습니다 |
| Podman | 컨트롤 플레인에 설치합니다. 이미지를 빌드하고 파일로 저장할 때 사용합니다 |
| yq | 컨트롤 플레인에 설치합니다 |

Apple Silicon Mac(M2)에서 box를 받아 둔 상태로 약 2분 15초 걸렸습니다.

### cka

기본 실습에서 워커를 2대로 줄이고 아래처럼 바꾼 구성입니다. Helm, Metrics Server, Gateway API(NGINX Gateway Fabric), 기본
StorageClass는 기본 실습과 같습니다.

| 바꾼 것 | 내용 |
|---|---|
| 쿠버네티스 패치 | 모든 노드에 그 마이너의 최신보다 한 패치 낮은 버전을 설치합니다. 컨트롤 플레인부터 `kubeadm upgrade`로 올리는 연습을 합니다 |
| ingress-nginx | IngressClass `nginx`. NGINX Gateway Fabric과 따로 LoadBalancer IP를 받습니다 |
| etcdctl, etcdutl | 컨트롤 플레인에 클러스터의 etcd와 같은 버전을 설치합니다 |

Apple Silicon Mac(M2)에서 box를 받아 둔 상태로 약 1분 45초 걸렸습니다.

### 기본 실습과의 공통점

- containerd가 Docker Hub 이미지를 미러에서 먼저 받습니다("기본 실습"의 "Docker Hub 이미지").
- 파일을 만드는 곳을 정하는 규칙이 같습니다. 새 폴더의 이름은 `k8slab-cks`, `k8slab-ckad`, `k8slab-cka`입니다. 그 폴더 안에서는 `k8slab up`만
  실행해도 되고 `k8slab up cks`도 같은 뜻입니다.
- `k8slab init cks`는 파일만 만듭니다.
- 구성은 `https://k8slab.kuberneteslab.dev/labs/<이름>/`(이 저장소의 `labs/<이름>/`)에서 받습니다. 받지 못하면 k8slab에 들어 있는
  구성을 사용합니다. 이미 만든 실습 폴더에서 VM을 새로 만들 때 확인된 최신 구성이 다르면 바꿀지 1번 묻고 `k8slab up --update`로도
  바꿉니다.

## k8slabfile

k8slab의 설정 파일입니다. 실습 폴더마다 `k8slabfile` 1개를 두고 TOML 문법으로 작성합니다. 같은 폴더에 Vagrantfile도 있으면
k8slabfile을 먼저 읽습니다.

프로그램이 아니라 데이터 파일입니다. 자주 바꾸는 값(워커 수, 버전 등)을 맨 위 `[vars]`에 모아 두고 VM은 `키 = 값`으로 적습니다.
`[vars]`의 값을 바꾸면 그 값을 참조하는 VM 설정이 따라 바뀝니다.

중괄호(`{N}`, `{i}`)는 TOML 문법이 아니라 k8slab이 값을 넣는 자리입니다. `{i}`에는 `count`로 만드는 VM의 번호(1, 2, 3)가
들어갑니다.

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
count = "{N}"                      # N대를 만듭니다. {i}에는 1, 2, 3이 차례로 들어갑니다
name = "w{i}-k8s-{k8s_V[0..5]}"    # w1-k8s-1.35.0, w2-k8s-1.35.0, w3-k8s-1.35.0
vm_name = "w{i}-k8s-{k8s_V[0..5]}(github_SysNet4Admin)"
hostname = "w{i}-k8s"
cpus = 1
memory = 1024
ip = "192.168.1.10{i}"             # 192.168.1.101, 192.168.1.102, 192.168.1.103
ssh_port = "6010{i}"               # 60101, 60102, 60103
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
| `title` | `up` 화면의 첫 줄에 보일 실습 이름. 값 참조를 사용할 수 있습니다 |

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
| `note` | 이 노드가 끝났는데 다른 노드가 남아 있으면 `up` 화면에 보여 줄 안내. 첫 줄은 제목, 들여 쓴 줄은 실행할 명령이고 명령 앞에 실습 폴더로 가는 `cd`를 붙여 보여 줍니다 |

숫자 칸(`count`, `cpus`, `memory`, `ssh_port`)에 `"6010{i}"`처럼 문자열을 지정하면 값을 넣은 뒤 숫자로 읽습니다.

`provision` 항목은 3가지입니다. 경로는 k8slabfile이 있는 폴더를 기준으로 합니다.

- `{ script = "파일", args = [...], env = { 이름 = "값" } }`: 셸 스크립트를 root로 실행합니다. `args`와 `env`는 없어도 됩니다
- `{ inline = "명령" }`: 셸 명령을 root로 실행합니다
- `{ copy = "파일", to = "게스트 경로" }`: 파일을 게스트로 복사합니다

모든 항목에 `title`(`up` 화면에 스크립트 이름 대신 보일 제목)과 `secs`(보통 걸리는 초. 남은 시간을 어림할 때 사용합니다)를 적을 수
있습니다. `title`, `secs`, `note`는 실습 환경에 영향을 주지 않으므로 `convert --check`가 비교하지 않습니다.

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

### 기본 이미지

k8slab은 box를 VirtualBox에 VM 1대로 가져와 기본 이미지로 두고 관리합니다. 실습 VM은 모두 이 기본 이미지의 디스크를 연결
복제(linked clone)해서 만듭니다. 실습 VM의 디스크에는 바뀐 부분만 저장하고 나머지는 기본 이미지의 디스크를 읽습니다. 그래서 VM마다
디스크 전체를 복사하지 않고 box도 1번만 가져옵니다.

| 항목 | 내용 |
|---|---|
| 이름 | `Ubuntu-k8s-<box 버전>-<amd64나 arm64>-base(k8slab)`. 지금은 `Ubuntu-k8s-1.0.0-amd64-base(k8slab)`(Apple Silicon Mac은 `arm64`)입니다 |
| 있는 곳 | VirtualBox의 `k8slab-base` 그룹. 파일은 VirtualBox의 VM 폴더(기본값은 홈 폴더의 `VirtualBox VMs`) 아래 `k8slab-base`에 있습니다 |
| 크기 | 약 3 GB(arm64 기준). CPU와 메모리는 사용하지 않습니다. 부팅하지 않는 VM입니다 |
| 개수 | box 버전과 아키텍처마다 1개입니다. 지금 box는 1.0.0 하나이므로 1개입니다 |

- 기본 이미지는 커지지 않습니다. 부팅하지 않고 스냅샷 `base`로 고정해 두어 디스크 파일이 바뀌지 않습니다. 사용하면서 커지는 것은
  실습 VM의 디스크이고 `k8slab destroy`로 지워집니다.
- 0.3.1부터 VirtualBox 관리자 창의 VM 목록에는 보이지 않습니다. 직접 다룰 VM이 아니기 때문입니다. `VBoxManage list vms`에는 보입니다.
  관리자 창에서도 보려면 `VBoxManage setextradata "<이름>" GUI/HideFromManager false`를 실행합니다.
- `up`이 끝난 뒤에도 실습 VM이 계속 사용합니다. 실습 VM이 있는 동안에는 지우면 안 됩니다. 그때 지우면 VirtualBox가 디스크는
  남기고 등록만 지웁니다. 실습 VM은 그대로 켜집니다. 0.3.1부터는 다음에 VM을 새로 만드는 `up`이 기본 이미지를 다시 등록합니다.
- `destroy`는 기본 이미지를 지우지 않습니다. 여러 실습 폴더가 함께 사용하고 다음 `up`에서 box를 다시 가져오지 않기 위해서입니다.
- k8slab으로 만든 VM을 모두 `destroy`한 뒤에는 지워도 됩니다. 다음 `up`이 받아 둔 box에서 다시 가져옵니다.

  ```bash
  VBoxManage list vms                                                    # 이름이 -base(k8slab)로 끝나는 VM
  VBoxManage unregistervm "Ubuntu-k8s-1.0.0-amd64-base(k8slab)" --delete
  ```

## 지원 범위

- box: `sysnet4admin/Ubuntu-k8s`
- 하이퍼바이저: VirtualBox 7.1 이상
- 호스트: Windows, macOS(Apple Silicon, Intel)

## 라이선스

k8slab은 MIT 라이선스로 배포합니다([LICENSE](LICENSE)). 베이그런트(Vagrant)로 만든 실습과 똑같이 동작하도록 VM 안에서 실행하는 셸 명령 일부는 베이그런트의 명령을 그대로 사용합니다. 출처와 저작권 표시는 [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md)에 있습니다.

베이그런트는 HashiCorp의 상표이고 VirtualBox는 Oracle의 상표입니다. k8slab은 HashiCorp, IBM, Oracle과 관련이 없는 독립 프로젝트입니다.

***
<p align="center">
<a href="https://promo.kuberneteslab.dev/ko/">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://promo.kuberneteslab.dev/images/readme/banner-ko-dark.png">
  <img src="https://promo.kuberneteslab.dev/images/readme/banner-ko-light.png" alt="리눅스 재단 자격증 할인 코드: CKA, CKS, MCPA 등 상시 30% 코드 KUBELAB30, 더 큰 할인은 눌러서 확인" width="720">
</picture>
</a>
</p>
