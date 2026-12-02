#!/bin/sh
# k8slab 설치(macOS). 터미널에서 실행한다.
#
#   curl -fsSL https://k8slab.kuberneteslab.dev/install.sh | sh
#
# 같은 명령을 다시 실행하면 최신 릴리스로 바꾼다. 환경 변수로 바꿀 수 있는 것:
#   K8SLAB_VERSION       받을 릴리스 태그(예: v0.1.0). 없으면 최신 릴리스
#   K8SLAB_INSTALL_DIR   설치할 폴더. 없으면 ~/.k8slab/bin
#   K8SLAB_DOWNLOAD_URL  압축 파일과 SHA256SUMS를 받을 주소(CI 시험용)
#
# 터미널(curl)로 받은 파일에는 macOS가 격리 표시를 붙이지 않으므로 Gatekeeper 창이 뜨지 않는다.
set -eu

REPO=sysnet4admin/k8slab
VERSION=${K8SLAB_VERSION:-latest}
INSTALL_DIR=${K8SLAB_INSTALL_DIR:-$HOME/.k8slab/bin}

fail() {
  echo "k8slab 설치 실패: $*" >&2
  exit 1
}

[ "$(uname -s)" = Darwin ] || fail "이 스크립트는 macOS용입니다. Windows에서는 PowerShell에서 install.ps1을 사용하세요."

# Rosetta로 실행된 터미널이어도 실제 CPU에 맞는 파일을 받는다
if [ "$(sysctl -n hw.optional.arm64 2>/dev/null || echo 0)" = 1 ]; then
  target=aarch64-apple-darwin
else
  target=x86_64-apple-darwin
fi

if [ -n "${K8SLAB_DOWNLOAD_URL:-}" ]; then
  base=$K8SLAB_DOWNLOAD_URL
elif [ "$VERSION" = latest ]; then
  base=https://github.com/$REPO/releases/latest/download
else
  base=https://github.com/$REPO/releases/download/$VERSION
fi

file=k8slab-$target.tar.gz
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

echo "k8slab($target, $VERSION)을 받습니다."
curl -fsSL --retry 3 -o "$tmp/$file" "$base/$file" || fail "다음 주소에서 받지 못했습니다: $base/$file"
curl -fsSL --retry 3 -o "$tmp/SHA256SUMS" "$base/SHA256SUMS" || fail "다음 주소에서 받지 못했습니다: $base/SHA256SUMS"

# 이름 앞의 *(바이너리 표시)와 ./는 sha256sum이 붙일 수 있는 표기라 떼고 비교한다
expected=$(awk -v f="$file" '{ n = $2; sub(/^\*/, "", n); sub(/^\.\//, "", n); if (n == f) print $1 }' "$tmp/SHA256SUMS")
actual=$(shasum -a 256 "$tmp/$file" | awk '{ print $1 }')
[ -n "$expected" ] || fail "SHA256SUMS에 $file 항목이 없습니다."
[ "$expected" = "$actual" ] || fail "받은 파일의 SHA-256이 SHA256SUMS와 다릅니다. 다시 실행해 보세요."

tar -xzf "$tmp/$file" -C "$tmp" k8slab
mkdir -p "$INSTALL_DIR"
# 실행 중인 k8slab이 있어도 바꿀 수 있도록 옆에 복사한 뒤 이름을 바꾼다
cp "$tmp/k8slab" "$INSTALL_DIR/k8slab.new"
chmod 755 "$INSTALL_DIR/k8slab.new"
mv -f "$INSTALL_DIR/k8slab.new" "$INSTALL_DIR/k8slab"
"$INSTALL_DIR/k8slab" --version >/dev/null || fail "설치한 파일이 실행되지 않습니다: $INSTALL_DIR/k8slab"
echo "설치했습니다: $INSTALL_DIR/k8slab ($("$INSTALL_DIR/k8slab" --version))"

# PATH에 없으면 셸 설정 파일에 1줄 더한다. 이미 있으면 다시 더하지 않는다
case ":$PATH:" in
  *":$INSTALL_DIR:"*) exit 0 ;;
esac
case "${SHELL:-}" in
  */zsh) rc=${ZDOTDIR:-$HOME}/.zshrc ;;
  */bash) rc=$HOME/.bash_profile ;;
  *) rc= ;;
esac
line="export PATH=\"$INSTALL_DIR:\$PATH\"  # k8slab"
if [ -z "$rc" ]; then
  echo "셸 설정 파일에 아래 줄을 더해 PATH를 설정하세요."
  echo "  $line"
  exit 0
fi
if ! grep -qsF "$line" "$rc"; then
  printf '\n%s\n' "$line" >> "$rc"
  echo "PATH를 더했습니다: $rc"
fi
echo "새 터미널을 열거나 아래 명령을 실행하면 k8slab을 사용할 수 있습니다."
echo "  source $rc"
