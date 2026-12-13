#!/usr/bin/env bash
# 쿠버네티스와 containerd를 설치하고 설정한다.
# 인자: $1 containerd 마이너 버전(예: 2.4), $2 노드 종류(CP 또는 W)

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

# 쿠버네티스는 k8s_env_build.sh가 등록한 마이너 저장소에서 가장 높은 패치를 설치한다.
# containerd는 docker 저장소에서 인자로 받은 마이너의 가장 높은 패치를 찾아 설치한다.
CTRD_VER=$(apt-cache madison containerd.io | awk '{print $3}' | grep "^$1\." | sort -V | tail -1)
if [ -z "$CTRD_VER" ]; then
  echo "containerd.io $1.x 패키지를 찾지 못했습니다." >&2
  exit 1
fi
apt-get install -y kubelet kubectl kubeadm containerd.io="$CTRD_VER"
# 나중에 apt upgrade로 버전이 바뀌지 않게 고정한다
apt-mark hold kubelet kubectl kubeadm containerd.io
# k8slab이 `up`의 끝 요약에 보여 준다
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
