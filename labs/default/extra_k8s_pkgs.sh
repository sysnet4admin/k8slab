#!/usr/bin/env bash
# All-in-one 구성 요소를 설치한다: Helm, MetalLB, NGINX Gateway Fabric, Metrics Server, NFS와 csi-driver-nfs.
# 인자: Helm, MetalLB, Gateway API, NGINX Gateway Fabric, Metrics Server, csi-driver-nfs 버전(예: 4.3.3 0.16.2 1.7.0 2.9.2 0.9.1 4.13.6)
HELM_V=$1
METALLB_V=$2
GWAPI_V=$3
NGF_V=$4
METRICS_V=$5
CSI_NFS_V=$6

# helm
curl -fsSL https://raw.githubusercontent.com/helm/helm/v$HELM_V/scripts/get-helm-4 | bash -s -- --version v$HELM_V
# helm completion on bash-completion dir & alias+
helm completion bash > /etc/bash_completion.d/helm
echo 'alias h=helm' >> ~/.bashrc
echo 'complete -F __start_helm h' >> ~/.bashrc

# metallb
kubectl apply -f https://raw.githubusercontent.com/metallb/metallb/v$METALLB_V/config/manifests/metallb-native.yaml

# MetalLB의 IP 범위와 L2 모드는 MetalLB 웹훅(controller)이 준비된 뒤에야 적용된다. controller는 워커가 추가된 뒤에 뜨므로 이
# 스크립트가 끝난 뒤에도 도는 systemd 작업이 적용될 때까지 10초마다 다시 시도한다(최대 30분). learning.kit은 540초, 600초 뒤에
# 1번씩 적용했는데 느린 PC에서는 그때까지 준비되지 않을 수 있었다.
cat <<'EOF' > /etc/kubernetes/k8slab-metallb.yaml
apiVersion: metallb.io/v1beta1
kind: IPAddressPool
metadata:
  name: k8s-svc-pool
  namespace: metallb-system
spec:
  addresses:
  - 192.168.1.11-192.168.1.99
---
apiVersion: metallb.io/v1beta1
kind: L2Advertisement
metadata:
  name: layer2-mode
  namespace: metallb-system
EOF
systemd-run --unit=k8slab-metallb-config --description="k8slab: MetalLB IP 범위와 L2 모드 적용" \
  --setenv=KUBECONFIG=/etc/kubernetes/admin.conf \
  /bin/bash -c 'for i in $(seq 1 180); do kubectl apply -f /etc/kubernetes/k8slab-metallb.yaml && exit 0; sleep 10; done; exit 1'

# nginx gateway fabric (loadbalancer): Gateway API CRD, NGF CRD, NGF, 기본 Gateway
kubectl apply --server-side -f https://github.com/kubernetes-sigs/gateway-api/releases/download/v$GWAPI_V/standard-install.yaml
kubectl apply --server-side -f https://raw.githubusercontent.com/nginx/nginx-gateway-fabric/v$NGF_V/deploy/crds.yaml
kubectl apply -f https://raw.githubusercontent.com/nginx/nginx-gateway-fabric/v$NGF_V/deploy/default/deploy.yaml
kubectl wait --for=condition=established --timeout=120s crd/gateways.gateway.networking.k8s.io
kubectl apply -f - <<'EOF'
apiVersion: gateway.networking.k8s.io/v1
kind: Gateway
metadata:
  name: nginx-gateway
spec:
  gatewayClassName: nginx
  listeners:
  - name: http
    port: 80
    protocol: HTTP
EOF

# metrics server - insecure mode
# 실습 환경이라 kubelet 인증서를 확인하지 않고(--kubelet-insecure-tls) kubelet에는 내부 IP로 접속한다
curl -fsSL https://github.com/kubernetes-sigs/metrics-server/releases/download/v$METRICS_V/components.yaml \
  | sed -E 's|^( *)- --kubelet-preferred-address-types=.*|\1- --kubelet-preferred-address-types=InternalIP\n\1- --kubelet-insecure-tls|' \
  | kubectl apply -f -

# NFS dir configuration
mkdir -p /nfs_shared/dynamic-vol
grep -q '^/nfs_shared/dynamic-vol ' /etc/exports \
  || echo "/nfs_shared/dynamic-vol 192.168.1.0/24(rw,sync,no_root_squash)" >> /etc/exports
systemctl enable nfs-server
systemctl restart nfs-server

# csi-driver-nfs installer
CSI_ADDR=https://raw.githubusercontent.com/kubernetes-csi/csi-driver-nfs/v$CSI_NFS_V/deploy/v$CSI_NFS_V
kubectl apply -f $CSI_ADDR/rbac-csi-nfs.yaml
kubectl apply -f $CSI_ADDR/csi-nfs-driverinfo.yaml
kubectl apply -f $CSI_ADDR/csi-nfs-controller.yaml
kubectl apply -f $CSI_ADDR/csi-nfs-node.yaml

# storageclass installer & set default storageclass
kubectl apply -f - <<'EOF'
apiVersion: storage.k8s.io/v1
kind: StorageClass
metadata:
  name: managed-nfs-storage
  annotations:
    storageclass.kubernetes.io/is-default-class: "true"
provisioner: nfs.csi.k8s.io
parameters:
  server: 192.168.1.10
  share: /nfs_shared/dynamic-vol
  # subDir pattern: creates directory as ${pvc.metadata.namespace}/${pvc.metadata.name}
  subDir: ${pvc.metadata.namespace}/${pvc.metadata.name}
reclaimPolicy: Delete
volumeBindingMode: Immediate
allowVolumeExpansion: true
EOF
