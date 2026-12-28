#!/usr/bin/env bash
# Initialize the control plane and install Cilium as the CNI.
# Arguments: $1 Cilium version (for example 1.20.6), $2 Cilium CLI version (for example 0.20.3)
set -euo pipefail
CILIUM_V=$1
CILIUM_CLI_V=$2
ARCH=$(dpkg --print-architecture)

# init kubernetes (w/ containerd)
# Initialize with the installed kubeadm version. k8s_pkg_cfg.sh installs the latest patch of the minor
kubeadm init --token 123456.1234567890123456 --token-ttl 0 \
             --kubernetes-version="$(kubeadm version -o short)" \
             --pod-network-cidr=172.16.0.0/16 --apiserver-advertise-address=192.168.1.10 \
             --cri-socket=unix:///run/containerd/containerd.sock

# config for master node only
mkdir -p "$HOME/.kube"
cp -f /etc/kubernetes/admin.conf "$HOME/.kube/config"
chown "$(id -u):$(id -g)" "$HOME/.kube/config"

# CNI: Cilium, installed with the Cilium CLI
curl -fsSL --retry 3 "https://github.com/cilium/cilium-cli/releases/download/v$CILIUM_CLI_V/cilium-linux-$ARCH.tar.gz" \
  | tar -xz -C /usr/local/bin cilium
# - Pods get addresses from the range given to kubeadm above. Cilium's own default (10.0.0.0/8) overlaps the
#   VirtualBox NAT network of the VMs (10.0.2.0/24).
# - One operator is enough for a lab (the default is two, on different nodes).
# - Cilium talks to the API server at its node address, not at the Service address (10.96.0.1). Without this, a
#   Cilium pod that restarts on a worker cannot start: once Cilium's own firewall rules exist, its connection to
#   10.96.0.1 leaves with the address of the VirtualBox NAT interface (10.0.2.15, the same on every VM).
cilium install --version "$CILIUM_V" \
  --set ipam.operator.clusterPoolIPv4PodCIDRList=172.16.0.0/16 \
  --set operator.replicas=1 \
  --set k8sServiceHost=192.168.1.10 \
  --set k8sServicePort=6443
# Wait until Cilium runs on this node, so that the node is Ready before the next steps
kubectl -n kube-system rollout status daemonset/cilium --timeout=10m \
  && kubectl wait --for=condition=Ready node/cp-k8s --timeout=2m \
  || echo "k8slab: Cilium is not ready yet. Check it later with: cilium status"
echo "k8slab: Cilium $CILIUM_V"

# kubectl and cilium completion on bash-completion dir
kubectl completion bash > /etc/bash_completion.d/kubectl
cilium completion bash > /etc/bash_completion.d/cilium

# alias kubectl to k
{
  echo 'alias k=kubectl'
  echo "alias kg='kubectl get'"
  echo "alias ka='kubectl apply -f'"
  echo "alias kd='kubectl delete -f'"
  echo 'complete -F __start_kubectl k'
} >> ~/.bashrc
