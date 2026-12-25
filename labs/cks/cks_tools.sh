#!/usr/bin/env bash
# Install the command-line tools on the control plane: yq, bom, kubesec, KubeLinter, Trivy, etcdctl and etcdutl.
# Arguments: versions of bom, kubesec, KubeLinter, Trivy, yq (for example 0.8.0 2.15.0 0.8.3 0.77.0 4.55.1)
set -euo pipefail
BOM_V=$1
KUBESEC_V=$2
KUBE_LINTER_V=$3
TRIVY_V=$4
YQ_V=$5
ARCH=$(dpkg --print-architecture)
BIN=/usr/local/bin
get() { curl -fsSL --retry 3 "$@"; }

# yq
get -o $BIN/yq "https://github.com/mikefarah/yq/releases/download/v$YQ_V/yq_linux_$ARCH"
chmod +x $BIN/yq

# bom
get -o $BIN/bom "https://github.com/kubernetes-sigs/bom/releases/download/v$BOM_V/bom-$ARCH-linux"
chmod +x $BIN/bom

# kubesec
get "https://github.com/controlplaneio/kubesec/releases/download/v$KUBESEC_V/kubesec_linux_$ARCH.tar.gz" \
  | tar -xz -C $BIN kubesec

# KubeLinter (the amd64 file has no architecture in its name)
case $ARCH in
  amd64) KL=kube-linter-linux ;;
  *) KL=kube-linter-linux_$ARCH ;;
esac
get "https://github.com/stackrox/kube-linter/releases/download/v$KUBE_LINTER_V/$KL.tar.gz" \
  | tar -xz -C $BIN kube-linter

# Trivy
case $ARCH in
  amd64) TR=64bit ;;
  arm64) TR=ARM64 ;;
  *) TR=$ARCH ;;
esac
get -o /tmp/trivy.deb "https://github.com/aquasecurity/trivy/releases/download/v$TRIVY_V/trivy_${TRIVY_V}_Linux-$TR.deb"
dpkg -i /tmp/trivy.deb
rm -f /tmp/trivy.deb
# Download the vulnerability database now, so that the first scan does not wait for it
trivy image --download-db-only --quiet \
  || echo "k8slab: could not download the Trivy database now. The first scan downloads it."

# etcdctl and etcdutl, the same version as the etcd of this cluster
ETCD_V=$(sed -nE 's|.*image: .*/etcd:v?([0-9]+\.[0-9]+\.[0-9]+).*|\1|p' /etc/kubernetes/manifests/etcd.yaml | head -1)
get "https://github.com/etcd-io/etcd/releases/download/v$ETCD_V/etcd-v$ETCD_V-linux-$ARCH.tar.gz" \
  | tar -xz -C $BIN --strip-components=1 "etcd-v$ETCD_V-linux-$ARCH/etcdctl" "etcd-v$ETCD_V-linux-$ARCH/etcdutl"

echo "k8slab: bom $BOM_V, kubesec $KUBESEC_V, KubeLinter $KUBE_LINTER_V, Trivy $TRIVY_V, etcdctl $ETCD_V, yq $YQ_V"
