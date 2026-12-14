#!/usr/bin/env bash
# Install and configure Kubernetes and containerd.
# Arguments: $1 containerd minor version (for example 2.4), $2 node type (CP or W)

# avoid 'dpkg-reconfigure: unable to re-open stdin: No file or directory'
export DEBIAN_FRONTEND=noninteractive

# update package list
apt-get update

# install NFS
if [ "$2" = 'CP' ]; then
  apt-get install nfs-server nfs-common -y
elif [ "$2" = 'W' ]; then
  apt-get install nfs-common -y
fi

# Kubernetes: install the highest patch from the minor repository that k8s_env_build.sh added.
# containerd: find and install the highest patch of the given minor from the docker repository.
CTRD_VER=$(apt-cache madison containerd.io | awk '{print $3}' | grep "^$1\." | sort -V | tail -1)
if [ -z "$CTRD_VER" ]; then
  echo "Could not find a containerd.io $1.x package." >&2
  exit 1
fi
apt-get install -y kubelet kubectl kubeadm containerd.io="$CTRD_VER"
# Hold the versions so that a later apt upgrade does not change them
apt-mark hold kubelet kubectl kubeadm containerd.io
# k8slab shows this line in the summary at the end of `up`
echo "k8slab: Kubernetes $(kubeadm version -o short), containerd ${CTRD_VER%%-*}"

# containerd configure to default and cgroup managed by systemd
containerd config default > /etc/containerd/config.toml
sed -i 's/SystemdCgroup = false/SystemdCgroup = true/g' /etc/containerd/config.toml

# avoid WARN&ERRO(default endpoints) when crictl run
cat <<EOF > /etc/crictl.yaml
runtime-endpoint: unix:///run/containerd/containerd.sock
image-endpoint: unix:///run/containerd/containerd.sock
EOF

# ready to install for k8s
systemctl restart containerd ; systemctl enable containerd
systemctl enable --now kubelet
