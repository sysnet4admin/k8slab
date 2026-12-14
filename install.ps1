# k8slab 설치(Windows). PowerShell에서 실행한다.
#
#   irm https://k8slab.kuberneteslab.dev/install.ps1 | iex
#
# 같은 명령을 다시 실행하면 최신 릴리스로 바꾼다. 환경 변수로 바꿀 수 있는 것:
#   K8SLAB_VERSION       받을 릴리스 태그(예: v0.1.0). 없으면 최신 릴리스
#   K8SLAB_INSTALL_DIR   설치할 폴더. 없으면 %USERPROFILE%\.k8slab\bin
#   K8SLAB_DOWNLOAD_URL  압축 파일과 SHA256SUMS를 받을 주소(CI 시험용)
#
# Windows PowerShell 5.1과 PowerShell 7에서 동작한다. iex로 실행되므로 exit를 사용하지 않는다(창이 닫힌다). 변수가 사용자의 셸에
# 남지 않도록 전체를 스크립트 블록 안에서 실행한다.
# 파일은 BOM 없는 UTF-8로 저장한다. irm은 BOM을 지우지 않아 BOM이 있으면 첫 줄의 #이 주석으로 읽히지 않는다(CI에서 확인했다).
# 그래서 이 파일을 Windows PowerShell 5.1에서 파일로 실행하면 한글이 시스템 코드 페이지로 읽혀 문법 오류가 날 수 있다. 지원하는
# 방법은 irm으로 받아 iex로 실행하는 것뿐이다(GitHub이 charset=utf-8로 보낸다). Windows는 기본 실행 정책이 Restricted라 받은
# .ps1 파일은 원래 실행되지 않는다.
& {
  $ErrorActionPreference = 'Stop'
  # Windows PowerShell 5.1은 진행 표시를 그리느라 받기가 매우 느려진다
  $ProgressPreference = 'SilentlyContinue'
  # 오래된 Windows PowerShell은 TLS 1.2를 기본으로 켜지 않아 GitHub에 접속하지 못한다
  [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

  $repo = 'sysnet4admin/k8slab'
  $version = if ($env:K8SLAB_VERSION) { $env:K8SLAB_VERSION } else { 'latest' }
  $installDir = if ($env:K8SLAB_INSTALL_DIR) { $env:K8SLAB_INSTALL_DIR } else { Join-Path $HOME '.k8slab\bin' }

  if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64' -or $env:PROCESSOR_IDENTIFIER -match '^ARM') {
    throw 'Failed to install k8slab: Windows on ARM is not supported.'
  }

  $base = if ($env:K8SLAB_DOWNLOAD_URL) { $env:K8SLAB_DOWNLOAD_URL }
          elseif ($version -eq 'latest') { "https://github.com/$repo/releases/latest/download" }
          else { "https://github.com/$repo/releases/download/$version" }

  $target = 'x86_64-pc-windows-msvc'
  $file = "k8slab-$target.zip"
  $tmp = Join-Path ([IO.Path]::GetTempPath()) ('k8slab-' + [guid]::NewGuid())
  New-Item -ItemType Directory -Path $tmp | Out-Null
  try {
    Write-Host "Downloading k8slab ($target, $version)"
    $zip = Join-Path $tmp $file
    $sums = Join-Path $tmp 'SHA256SUMS'
    try {
      Invoke-WebRequest -UseBasicParsing -Uri "$base/$file" -OutFile $zip
      Invoke-WebRequest -UseBasicParsing -Uri "$base/SHA256SUMS" -OutFile $sums
    } catch {
      throw "Failed to install k8slab: could not download from $base ($($_.Exception.Message))"
    }

    # 이름 앞의 *(바이너리 표시)와 ./는 sha256sum이 붙일 수 있는 표기라 떼고 비교한다
    $expected = Get-Content $sums | ForEach-Object {
      $f = $_ -split '\s+'
      if ($f.Count -ge 2 -and ($f[1] -replace '^\*', '' -replace '^\./', '') -eq $file) { $f[0] }
    } | Select-Object -First 1
    $actual = (Get-FileHash -Algorithm SHA256 $zip).Hash.ToLower()
    if (-not $expected) { throw "Failed to install k8slab: SHA256SUMS has no entry for $file." }
    if ($expected -ne $actual) { throw 'Failed to install k8slab: the SHA-256 of the downloaded file does not match SHA256SUMS. Try again.' }

    Expand-Archive -Path $zip -DestinationPath $tmp -Force
    New-Item -ItemType Directory -Force -Path $installDir | Out-Null
    $exe = Join-Path $installDir 'k8slab.exe'
    try {
      Copy-Item -Force (Join-Path $tmp 'k8slab.exe') $exe
    } catch {
      throw "Failed to install k8slab: could not replace $exe. Quit any running k8slab, then run the install command again."
    }
  } finally {
    Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
  }

  $installed = & $exe --version
  if ($LASTEXITCODE -ne 0) { throw "Failed to install k8slab: the installed file does not run: $exe" }
  Write-Host "Installed $exe ($installed)"

  # 사용자 PATH에 없으면 더한다. 레지스트리 값을 펼치지 않은 채로 읽고 저장해서 %USERPROFILE% 같은 기존 항목을 그대로 둔다.
  # 관리자 권한은 필요 없다
  $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
  $userPath = $key.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
  $entries = @($userPath -split ';' | Where-Object { $_ })
  if ($entries -notcontains $installDir) {
    $key.SetValue('Path', (($entries + $installDir) -join ';'), [Microsoft.Win32.RegistryValueKind]::ExpandString)
    # 새로 여는 터미널이 바뀐 PATH를 읽도록 환경 변수 변경을 알린다(SetEnvironmentVariable이 알림을 보낸다)
    [Environment]::SetEnvironmentVariable('K8SLAB_PATH_NOTIFY', '1', 'User')
    [Environment]::SetEnvironmentVariable('K8SLAB_PATH_NOTIFY', $null, 'User')
    Write-Host 'Added k8slab to the user PATH. New terminals can run k8slab too.'
  }
  $key.Close()
  if (($env:Path -split ';') -notcontains $installDir) { $env:Path = "$env:Path;$installDir" }
}
