#!/usr/bin/env bash
# Initialize the control plane and install Calico.
# Arguments: $1 Calico version (for example 3.33.1)
CALICO_V=$1

# init kubernetes (w/ containerd)
# Initialize with the installed kubeadm version. k8s_pkg_cfg.sh installs the latest patch of the minor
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

# Keep Calico working after the VMs are stopped for a long time and started again. This patches the upstream manifest
# with the fixes from the Calico manifest that learning.kit uses.
# - calico-node uses a token that does not expire instead of one that expires after about 1 hour
# - an init container replaces the 24-hour token that install-cni writes to the CNI config (calico-kubeconfig) with a
#   token that does not expire, and the CNI config folder is mounted read-only so that calico-node cannot overwrite it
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
