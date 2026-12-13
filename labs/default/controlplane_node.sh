#!/usr/bin/env bash
# 컨트롤 플레인을 초기화하고 Calico를 설치한다.
# 인자: $1 Calico 버전(예: 3.33.1)
CALICO_V=$1

# init kubernetes (w/ containerd)
# 설치된 kubeadm의 버전으로 초기화한다. 패치는 k8s_pkg_cfg.sh가 설치할 때 그 마이너의 최신을 받는다
kubeadm init --token 123456.1234567890123456 --token-ttl 0 \
             --kubernetes-version="$(kubeadm version -o short)" \
             --pod-network-cidr=172.16.0.0/16 --apiserver-advertise-address=192.168.1.10 \
             --cri-socket=unix:///run/containerd/containerd.sock

# config for master node only
mkdir -p $HOME/.kube
cp -f /etc/kubernetes/admin.conf $HOME/.kube/config
chown $(id -u):$(id -g) $HOME/.kube/config

# CNI: Calico
kubectl apply -f https://raw.githubusercontent.com/projectcalico/calico/v$CALICO_V/manifests/calico.yaml

# VM을 오래 멈췄다 다시 켜도 Calico가 동작하게 한다. learning.kit이 사용하는 Calico 매니페스트에 들어 있던 수정을 업스트림
# 매니페스트에 패치로 덧붙인다.
# - calico-node는 1시간 남짓이면 만료되는 토큰 대신 만료되지 않는 토큰을 사용한다
# - install-cni가 CNI 설정(calico-kubeconfig)에 적는 24시간 토큰을 init 컨테이너가 만료되지 않는 토큰으로 바꾸고 calico-node가
#   그 파일을 다시 덮어쓰지 못하게 CNI 설정 폴더를 읽기 전용으로 마운트한다
kubectl apply -f - <<'EOF'
apiVersion: v1
kind: Secret
metadata:
  name: calico-node-token
  namespace: kube-system
  annotations:
    kubernetes.io/service-account.name: calico-node
type: kubernetes.io/service-account-token
---
apiVersion: v1
kind: Secret
metadata:
  name: calico-cni-plugin-token
  namespace: kube-system
  annotations:
    kubernetes.io/service-account.name: calico-cni-plugin
type: kubernetes.io/service-account-token
EOF

cat <<'EOF' | sed "s|@CALICO_V@|$CALICO_V|" > /tmp/calico-node-patch.yaml
spec:
  template:
    spec:
      automountServiceAccountToken: false
      initContainers:
      - name: upgrade-ipam
        volumeMounts:
        - {mountPath: /var/run/secrets/kubernetes.io/serviceaccount, name: calico-node-token, readOnly: true}
      - name: install-cni
        volumeMounts:
        - {mountPath: /var/run/secrets/kubernetes.io/serviceaccount, name: calico-node-token, readOnly: true}
      - name: ebpf-bootstrap
        volumeMounts:
        - {mountPath: /var/run/secrets/kubernetes.io/serviceaccount, name: calico-node-token, readOnly: true}
      - name: patch-cni-kubeconfig
        image: quay.io/calico/node:v@CALICO_V@
        imagePullPolicy: IfNotPresent
        command: ["/bin/sh", "-c"]
        args:
        - |
          STATIC_TOKEN=$(cat /var/run/secrets/calico-cni-plugin/token)
          sed -i "s|    token:.*|    token: $STATIC_TOKEN|" /host/etc/cni/net.d/calico-kubeconfig
          sed -i 's|server: https://\[\([0-9.]*\)\]:\([0-9]*\)|server: https://\1:\2|' /host/etc/cni/net.d/calico-kubeconfig
          echo "patch-cni-kubeconfig: replaced token with static calico-cni-plugin token (no expiry), fixed server URL format"
        volumeMounts:
        - {mountPath: /host/etc/cni/net.d, name: cni-net-dir}
        - {mountPath: /var/run/secrets/calico-cni-plugin, name: calico-cni-plugin-token, readOnly: true}
        securityContext:
          privileged: true
      containers:
      - name: calico-node
        volumeMounts:
        - {mountPath: /host/etc/cni/net.d, name: cni-net-dir, readOnly: true}
        - {mountPath: /var/run/secrets/kubernetes.io/serviceaccount, name: calico-node-token, readOnly: true}
      volumes:
      - name: calico-node-token
        secret:
          secretName: calico-node-token
      - name: calico-cni-plugin-token
        secret:
          secretName: calico-cni-plugin-token
EOF
kubectl -n kube-system patch daemonset calico-node --type strategic --patch-file /tmp/calico-node-patch.yaml

# kubectl completion on bash-completion dir
kubectl completion bash >/etc/bash_completion.d/kubectl

# alias kubectl to k
echo 'alias k=kubectl'               >> ~/.bashrc
echo "alias kg='kubectl get'"        >> ~/.bashrc
echo "alias ka='kubectl apply -f'"   >> ~/.bashrc
echo "alias kd='kubectl delete -f'"  >> ~/.bashrc
echo 'complete -F __start_kubectl k' >> ~/.bashrc
