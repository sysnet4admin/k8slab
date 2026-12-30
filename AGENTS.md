# k8slab 작업 안내

k8slab은 강의와 책의 Vagrantfile을 그대로 읽어 VirtualBox에 쿠버네티스 실습 환경을 만드는 도구다. 베이그런트(Vagrant)가
하던 일(VM과 네트워크 생성, 프로비저닝 스크립트 실행)만 한다. Rust로 작성하고 Windows와 macOS용 실행 파일 하나로 배포한다.
사용법과 k8slabfile 형식은 `README.md`에 있다.

## 범위

- 대상은 `tools/sync-fixtures.sh`의 `REPOS`에 있는 저장소다. sysnet4admin의 쿠버네티스 강의 저장소 4개, 『요즘 개발자를 위한
  쿠버네티스/도커』(2판) 저장소, `sysnet4admin/Research`의 시험 클러스터에서 Ubuntu box를 사용하는 Vagrantfile이다. 앤서블 강의와
  책은 대상이 아니다.
- box는 `sysnet4admin/Ubuntu-k8s`만 지원한다. 하이퍼바이저는 VirtualBox만, 호스트는 Windows와 macOS만 지원한다.
- 하위 명령과 옵션은 베이그런트와 같게 둔다. 수강생은 영상의 `vagrant up`에서, 자동화 스크립트는 `vagrant`에서 프로그램 이름만
  바꾸면 되게 하기 위해서다.
- 베이그런트에서 불편했던 점은 그대로 따라 하지 않고 개선한다. 베이그런트에 없다는 것은 더하지 않을 이유가 아니다. 다만 짧은
  옵션은 자주 사용하는 것에만 둔다. 가끔 사용하거나 파일과 VM을 크게 바꾸는 것(`up --update` 등)은 잘못 입력하기 쉬우므로 긴
  이름만 둔다.
- 지금 대상에 필요한 것만 만든다. 새 목적이 생기면 그때 기능을 더하고 미리 일반화하지 않는다.
- 강의 영상에 나오는 명령과 결과가 달라지면 안 된다. 실습 저장소의 동작을 바꾸는 우회는 k8slab 안에서 처리한다.
- box를 받는 주소(`https://box.kuberneteslab.dev`)는 강의 저장소와 책에 이미 들어가 있어 바꾸지 않는다.
- 설치 주소(`https://k8slab.kuberneteslab.dev/install.sh`, `install.ps1`)도 강의 자료와 책에 들어가므로 바꾸지 않는다. 이 주소는
  리다이렉트로 이 저장소 main 브랜치의 `install.sh`, `install.ps1`을 가리킨다. 그래서 main의 설치 스크립트 2개는 늘 동작하는 상태로 둔다.
  CI의 macOS와 Windows `test` 작업이 설치 스크립트 2개도 시험한다(작업을 나누면 macOS 러너를 2대 기다려야 한다).
- 기본 실습 템플릿(`labs/default/`)도 main의 것을 k8slab이 곧바로 받아 사용한다. 버전을 바꾸면 실제 VM으로 4노드를 확인한 뒤
  main에 올린다. 시험용 실습 템플릿(`labs/cks/`, `labs/ckad/`, `labs/cka/`)도 같다. 쿠버네티스 마이너는 지금 시험의 버전으로 고정한다.

## 설정 파일

- k8slab의 설정 파일은 실습 폴더마다 1개 두는 `k8slabfile`이고 TOML 문법으로 작성한다. 다른 이름이나 별도 설정 파일을 두지 않는다.
- 폴더에 k8slabfile과 Vagrantfile이 모두 있으면 k8slabfile을 먼저 읽는다. 둘 중 1개만 있으면 그 파일을 읽는다.
- k8slabfile은 프로그램이 아니라 데이터 파일이다. 자주 바꾸는 값은 `[vars]`에 모으고 VM은 `키 = 값`으로 적는다. 문자열 안에서는
  `{이름}`, `{이름[a..b]}`, `{i}`만 사용하고 반복은 `count` 1가지만 둔다. 조건문, 중첩 반복, 계산은 두지 않는다. Vagrantfile(Ruby)의
  프로그래밍 기능을 k8slabfile에 다시 만들지 않는다.
- 형식이나 표기를 바꾸자는 제안은 유지보수가 쉬워진다는 근거가 있을 때만 한다. 다른 도구(Helm 등)에서 익숙하다는 것은 근거가
  아니다.
- `{i}`는 파일 안에 정한 곳이 없어 처음 보는 사람에게 이상해 보인다. 표기는 그대로 두고 `count` 줄의 주석으로 설명한다. README 예제,
  실습 템플릿, `convert`가 만드는 파일에 있다. `count`가 있는 노드를 더하면 같은 주석을 단다.
- 내부 모델(`src/lab/mod.rs`)은 베이그런트의 개념(provider, forwarded_port 등)이 아니라 k8slab의 개념(노드, IP, SSH 포트, 프로비저닝)으로
  둔다. Vagrantfile은 이 모델로 바꿔서 읽는다. 그래야 Vagrantfile 해석을 지워도 나머지가 그대로 남는다.
- 모든 VM에 공통인 box와 VirtualBox 그룹은 `[lab]`에 둔다. 모르는 키와 옮길 수 없는 설정은 조용히 버리지 않고 오류로 알린다.
- `convert`는 Vagrantfile의 구문 트리를 보고 옮긴다. `(1..N).each`에 define 1개만 있는 반복은 `count`가 되고 그 밖의 반복(배열
  반복, 중첩 반복, 반복 변수로 조건을 거는 반복)은 VM을 하나씩 펼쳐 적는다. 펼친 반복에 사용한 변수는 `[vars]`에 두지 않고 값을
  직접 적는다. 옮긴 결과는 Vagrantfile 실행 결과와 같은지 확인한 뒤에만 작성한다.
- 지금 있는 Vagrantfile은 강의 영상이 그 파일을 기준으로 하므로 지우지 않는다. 언제 지울지는 저장소마다 정한다.

## Vagrantfile 해석(호환용)

Vagrantfile 해석은 저장소들이 k8slabfile로 옮겨 가는 동안 사용하는 호환 기능이다. 해석기를 키우지 않는다. Ruby 함수처럼 해석기가
다루지 않는 문법을 사용하는 프로젝트는 k8slabfile로 옮긴다.

- `src/vagrantfile/`는 Ruby 전체가 아니라 대상 Vagrantfile이 사용하는 문법만 해석한다(변수, 문자열 치환, 범위 잘라내기, `each` 반복,
  `if`, 해시, `` `uname -m` ``).
- 정답은 `tools/oracle.rb`다. Vagrantfile을 실제 Ruby로 실행하되 베이그런트 대신 설정 호출만 기록한다. `tests/fixtures.rs`가 Rust 해석
  결과와 정답을 Vagrantfile마다, arm64와 x86_64 각각 비교한다.
- 대상 Vagrantfile이 바뀌면 `tools/sync-fixtures.sh`로 시험 자료를 다시 만들고 `cargo test`를 실행한다. 골든 파일 대상이 바뀌었으면
  `K8SLAB_UPDATE_GOLDEN=1 cargo test --test convert`로 다시 만들고 차이를 확인한다. 새 문법이 나오면 `tools/oracle.rb`와
  `src/vagrantfile/`를 같은 규칙으로 함께 수정한다. 한쪽만 수정하지 않는다.
- define 없이 `config.vm`에 바로 설정하면 베이그런트처럼 "default" VM 하나로 본다. define과 함께 사용하는 경우는 지원하지 않는다.
  포워딩 설정이 없으므로 베이그런트처럼 SSH를 2222번에서 시작해 빈 포트를 찾는다(2판 책 2.1.3).
- VMware 설정만 있는 VM이 있다(harbor 실습 2개는 arm64에서만, learning.kit의 `2.4-add-node4/k8s-adv`와 `7.9/k8s-UpTo-10GiB/arm64`는
  arm64와 x86_64 모두). VirtualBox 설정이 없으면 VMware 설정의 CPU와 메모리를 사용한다. 아키텍처마다 결과가 다르면 VirtualBox 쪽의 VM
  이름과 그룹을 사용한다(`src/lab/from_vagrant.rs`, `src/lab/convert.rs`). 그 밖의 차이는 오류다.

## 베이그런트와 같게 맞춘 동작

- 설계와 근거는 `docs/up.md`(`up`), `docs/commands.md`(`halt`, `destroy`, `status`, `ssh`, `snapshot`)에 있다. 베이그런트와 같게 맞출
  동작마다 베이그런트 소스 경로를 적었다. 동작을 바꾸면 이 문서도 함께 수정한다.
- `up`의 VirtualBox 동작은 셸 시제품 `tools/reference/k8s-lab.sh`를 따른다.
- 의도적으로 다르게 한 것: CRLF 스크립트를 LF 1개로 바꾼다(베이그런트는 LF 2개로 바꿔 줄 끝 `\`가 끊긴다). 근거는 `docs/up.md`의
  "프로비저닝"에 있다.
- 베이그런트의 문자열(게스트에서 실행하는 셸 명령, `ssh` 옵션, 출력 형식)을 더하거나 바꾸면 `THIRD-PARTY-NOTICES.md`의 표도 함께
  수정한다. 이 파일은 저장소와 릴리스 압축 파일에 함께 들어간다. 그 문자열은 MIT 라이선스인 버전(v2.3.7이나 main)에 있는 것만 사용한다.
- `status`와 `ssh -c`의 출력 형식은 자동화 스크립트가 그대로 읽으므로 바꾸지 않는다(`docs/commands.md`).
- `upload`는 만들지 않는다. 추가 디스크와 프로비저닝의 reboot는 대상 Vagrantfile이 사용하지 않아 만들지 않았다.

## 구성

| 위치 | 내용 |
|---|---|
| `src/` | 명령(`main.rs`, `up.rs`, `manage.rs`, `sshcmd.rs`), VirtualBox(`vbox.rs`), box(`boxes.rs`), 게스트 작업(`guest.rs`, `ssh.rs`), 노드 상태(`state.rs`), Vagrantfile 해석기(`vagrantfile/`) |
| `src/lab/` | 실습 환경 모델(`mod.rs`), k8slabfile 읽기, 펼치기, 작성(`k8slabfile.rs`, `placeholder.rs`), Vagrantfile을 모델로 바꾸기(`from_vagrant.rs`)와 k8slabfile로 옮기기(`convert.rs`) |
| `labs/default/` | 기본 실습 템플릿(`up default`, `init`). main의 것을 k8slab이 받아 사용하고 릴리스할 때의 것은 실행 파일에 넣는다(`src/default_lab.rs`) |
| `labs/cks/`, `labs/ckad/`, `labs/cka/` | 시험용 실습 템플릿(`up cks`, `up ckad`, `up cka`, `init <이름>`). 받는 방법은 기본 실습과 같다. `labs/ckad/`와 `labs/cka/`에서 기본 실습과 이름이 같은 스크립트는 내용도 같게 둔다(`labs/cka/k8s_pkg_cfg.sh`만 다르다) |
| `THIRD-PARTY-NOTICES.md` | 베이그런트에서 온 부분의 출처, 저작권 표시, 라이선스와 상표 안내. 릴리스 압축 파일에도 들어간다 |
| `THIRD-PARTY-LICENSES.txt` | 실행 파일에 들어가는 Rust 라이브러리의 저작권 표시와 라이선스. `tools/third-party-licenses.py`가 만들고 의존성과 맞는지 `tests/licenses.rs`가 본다. 의존성을 바꾸면 다시 만든다 |
| `install.sh`, `install.ps1` | 설치 스크립트(macOS, Windows). Releases에서 받아 SHA-256을 확인하고 `~/.k8slab/bin`에 둔 뒤 PATH에 더한다 |
| `tests/` | 해석기와 oracle 비교(`fixtures.rs`, 시험 자료 `fixtures/`), 변환 시험과 골든 파일(`convert.rs`, `golden/`), 실제 sshd 시험(`ssh.rs`) |
| `docs/` | `up`과 나머지 명령의 설계 |
| `tools/` | 정답 생성기(`oracle.rb`), 시험 자료 스크립트(`sync-fixtures.sh`), `up`의 참고인 셸 시제품(`reference/k8s-lab.sh`) |
| `.github/workflows/ci.yml` | push마다 리눅스, macOS, Windows에서 시험한다. 실제 sshd 시험, 정답이 oracle과 같은지, 설치 스크립트도 확인한다 |
| `.github/workflows/release.yml` | `v*` 태그에서 macOS(arm64, x86_64)와 Windows 실행 파일을 Releases에 올린다. 직접 실행하면 실행 파일만 아티팩트로 만든다 |

## 확인

```bash
cargo test
tools/sync-fixtures.sh   # 대상 저장소에서 Vagrantfile과 정답을 다시 만든다(ruby, git 필요)
cargo run -- plan -f <Vagrantfile> --arch arm64
cargo run -- convert <폴더>            # 폴더의 Vagrantfile을 k8slabfile로 바꾼다
cargo run -- convert --check <폴더>    # k8slabfile과 Vagrantfile이 같은 모델인지 비교한다
tools/third-party-licenses.py          # 의존성을 바꾼 뒤 라이브러리 고지를 다시 만든다(cargo-about 필요)
```

- CI에서는 VM을 띄울 수 없다. VM 동작을 바꾸면 실제 VM으로 확인한다. Windows와 macOS의 차이(호스트 전용 네트워크, 경로, 권한)가
  있는 곳은 Windows와 macOS 모두에서 본다.
- 실제 VM으로 시험할 때는 VirtualBox 관리자 창을 닫아 둔다. 오래 켜 둔 관리자 창이 VM을 많이 만들고 지우는 동안 메모리를 수십 GB까지
  차지한 일이 있었다.
- Windows에서 호스트 전용 어댑터를 처음 만들 때는 관리자 권한(UAC) 창이 2번 뜬다(만들기, IP 지정). 베이그런트와 같은 동작이다.
- Windows 하이퍼바이저(Hyper-V, 가상 머신 플랫폼 등)가 켜진 PC에서는 VirtualBox가 Hyper-V를 거쳐 VM을 실행하고 CPU가 여러 개인
  VM의 부팅이 멈추거나 프로비저닝 도중 게스트가 몇 분씩 멈출 수 있다(베이그런트도 같다). k8slab은 이때 CPU 1개로 부팅한 뒤 늘리고
  프로비저닝 연결을 15분까지 기다린다(`docs/up.md`). 이 경로나 부팅 순서를 바꾸면 하이퍼바이저를 켠 Windows PC와 끈 PC 모두에서
  확인한다.

## 그 밖의 규칙

- 문서와 코드 주석은 한국어로 "~다"로 작성한다. 커밋 메시지는 한국어로 작성하고 AI 어트리뷰션 트레일러를 넣지 않는다.
- 터미널 출력, 오류 메시지, `--help`, `convert`가 k8slabfile에 적는 주석, 기본 실습 템플릿의 주석과 단계 이름은 영어로
  작성한다. 한국어로만 출력하는 CLI는 드물고 언어 설정을 따르게 하면 PC마다 화면이 달라지며 문구를 2개씩 따로 관리해야 한다.
  한국어 설명은 README에 작성한다.
  - cargo, git, kubectl처럼 짧고 평이하게 작성한다. 이모지와 em dash는 사용하지 않는다.
  - `==>` 줄은 첫 글자만 대문자로 하고 마침표를 찍지 않는다. 시작하는 일은 `-ing`(`==> Downloading box`), 결과는 과거형이다.
    진행 화면의 단계 이름은 명령형(`Create and boot VM`)이다.
  - 완전한 문장은 마침표로 끝낸다. 사용자가 할 일은 "Run `k8slab up` again."처럼 명령형으로 작성하고 문장 안의 명령은 백틱으로
    감싼다. 시간은 `18s`, `1m 5s`로 적는다. 수가 1일 수 있으면 단수와 복수를 나눈다. 안쪽 오류는 다른 문구에 끼워 넣도록
    소문자로 시작하고 마침표를 찍지 않는다. 끝에서 보여 줄 때 첫 글자를 대문자로 바꾼다(`main.rs`의 `sentence`).
  - Windows 메뉴 이름 대신 언어와 관계없는 명령(`optionalfeatures`, `start windowsdefender://coreisolation`)을 안내한다. 수강생의
    Windows는 한국어라 영어 메뉴 이름으로는 찾기 어렵다.
- 바뀐 것은 `CHANGELOG.md`에 버전마다 적는다. 공개 저장소의 커밋은 내보낸 스냅샷이라 커밋 기록으로는 무엇이 바뀌었는지 알 수
  없기 때문이다. 수강생에게 보이는 동작(출력, 옵션, 지원 범위, 고친 문제)만 적고 내부 구조 변경은 적지 않는다. 릴리스 노트는 그
  버전의 절에 설치 명령을 더해 만든다.
- 릴리스는 `v*` 태그로 한다. 태그를 올리면 Release 워크플로가 실행 파일과 SHA256SUMS를 Releases에 올린다. `-`가 들어간
  태그(`v0.1.0-rc.1` 등)는 사전 릴리스가 되고 최신 릴리스로 잡히지 않는다. macOS 실행 파일 2개는 러너 1대에서 만든다. 러너를 받지
  못해 작업이 취소되면 실패한 작업만 다시 실행한다(`gh run rerun <실행 ID> --failed`). CI는 태그에서 돌지 않는다.
- 릴리스 압축 파일 이름에는 버전을 넣지 않는다(`k8slab-<타깃>.tar.gz`, `.zip`). 설치 스크립트가 `releases/latest/download/<이름>`으로
  받기 때문이다.
