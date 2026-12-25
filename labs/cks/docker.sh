#!/usr/bin/env bash
# Install Docker next to containerd on this node (for the Docker daemon hardening tasks).
# The docker repository is already added by k8s_env_build.sh and its package list is downloaded by k8s_pkg_cfg.sh.
set -euo pipefail
export DEBIAN_FRONTEND=noninteractive
export NEEDRESTART_SUSPEND=1

# Keep IP forwarding on after a reboot. If Docker has to turn it on when it starts, it also sets the policy of the
# FORWARD chain to DROP, which can block pod traffic.
echo 'net.ipv4.ip_forward = 1' > /etc/sysctl.d/99-k8slab.conf
sysctl -q --system

if ! apt-get install -y --no-install-recommends docker-ce docker-ce-cli; then
  echo "k8slab: install failed with the quick package lists; running a full apt-get update and trying again"
  apt-get update
  apt-get install -y --no-install-recommends docker-ce docker-ce-cli
fi
systemctl enable --now docker
echo "k8slab: Docker $(docker version --format '{{.Server.Version}}') on $(hostname)"
