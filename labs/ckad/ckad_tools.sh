#!/usr/bin/env bash
# Add what the CKAD exam environment has on top of the default lab setup: ingress-nginx, Podman and yq.
# Arguments: $1 ingress-nginx version, $2 yq version (for example 1.15.1 4.55.1)
set -euo pipefail
export DEBIAN_FRONTEND=noninteractive
export NEEDRESTART_SUSPEND=1
INGRESS_NGINX_V=$1
YQ_V=$2
ARCH=$(dpkg --print-architecture)

# ingress-nginx (IngressClass nginx, Service type LoadBalancer with an IP from MetalLB)
kubectl apply -f "https://raw.githubusercontent.com/kubernetes/ingress-nginx/controller-v$INGRESS_NGINX_V/deploy/static/provider/cloud/deploy.yaml"

# Podman, for building images and saving them to a file.
# The package ships a CNI configuration (/etc/cni/net.d/87-podman-bridge.conflist). If it appears before Calico writes
# its own, containerd uses it, and the first pods (CoreDNS) get addresses of the Podman bridge that other nodes cannot
# reach. Podman itself uses netavark and does not read the file, so tell dpkg to leave it out.
echo 'path-exclude=/etc/cni/net.d/87-podman-bridge.conflist' > /etc/dpkg/dpkg.cfg.d/k8slab-podman
# It is in the Ubuntu universe repository, which the quick package list update of k8s_pkg_cfg.sh leaves out.
apt-get update
apt-get install -y podman
echo "k8slab: Podman $(podman version --format '{{.Version}}') on $(hostname)"

# yq
curl -fsSL --retry 3 -o /usr/local/bin/yq "https://github.com/mikefarah/yq/releases/download/v$YQ_V/yq_linux_$ARCH"
chmod +x /usr/local/bin/yq
