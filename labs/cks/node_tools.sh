#!/usr/bin/env bash
# Install the tools that run on every node: Falco (as a systemd service) and kube-bench.
# Arguments: $1 Falco version (for example 0.45.2), $2 kube-bench version (for example 0.17.0)
set -euo pipefail
export DEBIAN_FRONTEND=noninteractive
export NEEDRESTART_SUSPEND=1
FALCO_V=$1
KUBE_BENCH_V=$2
ARCH=$(dpkg --print-architecture)

# Falco from its apt repository
curl -fsSL --retry 3 https://falco.org/repo/falcosecurity-packages.asc \
  | gpg --dearmor --yes -o /usr/share/keyrings/falco-archive-keyring.gpg
echo "deb [signed-by=/usr/share/keyrings/falco-archive-keyring.gpg] https://download.falco.org/packages/deb stable main" \
  > /etc/apt/sources.list.d/falcosecurity.list
# - modern eBPF driver: it needs no kernel module and no kernel headers
# - falcoctl is off: it would replace the rules files with newer ones while you practice
export FALCO_FRONTEND=noninteractive
export FALCO_DRIVER_CHOICE=modern_ebpf
export FALCOCTL_ENABLED=no
# Update only the Falco package list. If the install fails, fall back to a full update.
apt-get update -o Dir::Etc::SourceList=/etc/apt/sources.list.d/falcosecurity.list -o Dir::Etc::SourceParts=/dev/null \
  -o APT::Get::List-Cleanup=false -o Acquire::Languages=none || true
if ! apt-get install -y "falco=$FALCO_V"; then
  echo "k8slab: install failed with the quick package lists; running a full apt-get update and trying again"
  apt-get update
  apt-get install -y "falco=$FALCO_V"
fi
systemctl enable --now falco-modern-bpf.service
echo "k8slab: Falco $FALCO_V (systemd service falco-modern-bpf on every node)"

# kube-bench: the package has the binary and the benchmark files (/etc/kube-bench/cfg)
curl -fsSL --retry 3 -o /tmp/kube-bench.deb \
  "https://github.com/aquasecurity/kube-bench/releases/download/v$KUBE_BENCH_V/kube-bench_${KUBE_BENCH_V}_linux_$ARCH.deb"
dpkg -i /tmp/kube-bench.deb
rm -f /tmp/kube-bench.deb
