#!/usr/bin/env bash
# Add what the CKA practice needs on top of the default lab setup: ingress-nginx, etcdctl and etcdutl.
# Arguments: $1 ingress-nginx version (for example 1.15.1)
set -euo pipefail
INGRESS_NGINX_V=$1
ARCH=$(dpkg --print-architecture)

# ingress-nginx (IngressClass nginx, Service type LoadBalancer with an IP from MetalLB)
kubectl apply -f "https://raw.githubusercontent.com/kubernetes/ingress-nginx/controller-v$INGRESS_NGINX_V/deploy/static/provider/cloud/deploy.yaml"

# etcdctl and etcdutl, the same version as the etcd of this cluster
ETCD_V=$(sed -nE 's|.*image: .*/etcd:v?([0-9]+\.[0-9]+\.[0-9]+).*|\1|p' /etc/kubernetes/manifests/etcd.yaml | head -1)
curl -fsSL --retry 3 "https://github.com/etcd-io/etcd/releases/download/v$ETCD_V/etcd-v$ETCD_V-linux-$ARCH.tar.gz" \
  | tar -xz -C /usr/local/bin --strip-components=1 "etcd-v$ETCD_V-linux-$ARCH/etcdctl" "etcd-v$ETCD_V-linux-$ARCH/etcdutl"
echo "k8slab: ingress-nginx $INGRESS_NGINX_V, etcdctl $ETCD_V"
