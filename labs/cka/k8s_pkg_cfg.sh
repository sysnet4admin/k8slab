#!/usr/bin/env bash
# Install and configure Kubernetes and containerd.
# Arguments: $1 containerd minor version (for example 2.4), $2 node type (CP or W),
#            $3 Kubernetes patch: latest, or prev for one patch behind the latest (for practicing an upgrade)

# avoid 'dpkg-reconfigure: unable to re-open stdin: No file or directory'
export DEBIAN_FRONTEND=noninteractive
# skip the needrestart check after each install (the VM is new; nothing needs restarting)
export NEEDRESTART_SUSPEND=1

# Update only the package lists this lab installs from: Kubernetes, Docker and Ubuntu main (without backports and
# translations). A full apt-get update downloads about 16 MB of lists per node from the slow Ubuntu ports mirror.
# If this fails, or the install below fails, fall back to a full update.
quick_update() {
  local d=/tmp/k8slab-apt
  rm -rf "$d" && mkdir -p "$d" || return 1
  [ -f /etc/apt/sources.list.d/ubuntu.sources ] || return 1
  sed -e 's/^Components:.*/Components: main/' -e '/^Suites:/s/ [a-z]*-backports//' \
    /etc/apt/sources.list.d/ubuntu.sources > "$d/ubuntu.sources" || return 1
  cp /etc/apt/sources.list.d/kubernetes.list /etc/apt/sources.list.d/docker.list "$d/" || return 1
  apt-get update -o Dir::Etc::SourceList=/dev/null -o Dir::Etc::SourceParts="$d" \
    -o APT::Get::List-Cleanup=false -o Acquire::Languages=none
}
if ! quick_update; then
  echo "k8slab: the quick package list update failed; running a full apt-get update"
  apt-get update
fi

# Kubernetes: the highest patch in the minor repository that k8s_env_build.sh added, or the one before it.
K8S_ALL=$(apt-cache madison kubeadm | awk '{print $3}' | sort -uV)
K8S_VER=$(echo "$K8S_ALL" | tail -1)
if [ "${3:-latest}" = prev ]; then
  K8S_VER=$(echo "$K8S_ALL" | tail -2 | head -1)
fi
if [ -z "$K8S_VER" ]; then
  echo "Could not find a kubeadm package." >&2
  exit 1
fi
# containerd: find and install the highest patch of the given minor from the docker repository.
CTRD_VER=$(apt-cache madison containerd.io | awk '{print $3}' | grep "^$1\." | sort -V | tail -1)
if [ -z "$CTRD_VER" ]; then
  echo "Could not find a containerd.io $1.x package." >&2
  exit 1
fi
# NFS: server and client on the control plane, client on the workers
if [ "$2" = 'CP' ]; then
  NFS="nfs-server nfs-common"
else
  NFS="nfs-common"
fi
# one install for everything (each apt-get install runs the dpkg triggers again)
# crictl comes from cri-tools. The kubeadm package of Kubernetes 1.37 no longer depends on it, so name it here.
# shellcheck disable=SC2086
PKGS="$NFS kubelet=$K8S_VER kubectl=$K8S_VER kubeadm=$K8S_VER cri-tools containerd.io=$CTRD_VER"
if ! apt-get install -y $PKGS; then
  echo "k8slab: install failed with the quick package lists; running a full apt-get update and trying again"
  apt-get update
  # shellcheck disable=SC2086
  apt-get install -y $PKGS || exit 1
fi
# Hold the versions so that a later apt upgrade does not change them
apt-mark hold kubelet kubectl kubeadm containerd.io
# k8slab shows this line in the summary at the end of `up`
if [ "${3:-latest}" = prev ]; then
  echo "k8slab: Kubernetes $(kubeadm version -o short) (one patch behind, for upgrade practice), containerd ${CTRD_VER%%-*}"
else
  echo "k8slab: Kubernetes $(kubeadm version -o short), containerd ${CTRD_VER%%-*}"
fi

# containerd configure to default and cgroup managed by systemd
containerd config default > /etc/containerd/config.toml
sed -i 's/SystemdCgroup = false/SystemdCgroup = true/g' /etc/containerd/config.toml

# Give up on an image download that makes no progress for 5 minutes and try it again. By default containerd does not count a
# download that stalls before its first 1 MiB, so it waits forever and `up` never ends (containerd/containerd#14791).
sed -i 's/use_local_image_pull = false/use_local_image_pull = true/' /etc/containerd/config.toml

# Look for Docker Hub images on Google's mirror (mirror.gcr.io) first. Without an account, Docker Hub allows 100 pulls an
# hour for each IP address, and a classroom that shares one address can use that up. An image that the mirror does not
# have, or cannot serve, comes from Docker Hub. To turn this off, delete hosts.toml.
mkdir -p /etc/containerd/certs.d/docker.io
cat <<'EOF' > /etc/containerd/certs.d/docker.io/hosts.toml
server = "https://registry-1.docker.io"

[host."https://mirror.gcr.io"]
  capabilities = ["pull", "resolve"]
EOF
sed -i "/io.containerd.cri.v1.images'.registry\]/,/config_path/ s|config_path = .*|config_path = '/etc/containerd/certs.d'|" \
  /etc/containerd/config.toml

# avoid WARN&ERRO(default endpoints) when crictl run
cat <<EOF > /etc/crictl.yaml
runtime-endpoint: unix:///run/containerd/containerd.sock
image-endpoint: unix:///run/containerd/containerd.sock
EOF

# ready to install for k8s
systemctl restart containerd ; systemctl enable containerd
systemctl enable --now kubelet
