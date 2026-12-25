#!/usr/bin/env bash
# Install the cluster add-ons: MetalLB, ingress-nginx and Istio.
# Arguments: $1 MetalLB version, $2 ingress-nginx version, $3 Istio version (for example 0.16.2 1.15.1 1.32.2)
set -euo pipefail
METALLB_V=$1
INGRESS_NGINX_V=$2
ISTIO_V=$3
ARCH=$(dpkg --print-architecture)

# metallb: gives the ingress-nginx Service a LoadBalancer IP that your computer can reach
kubectl apply -f "https://raw.githubusercontent.com/metallb/metallb/v$METALLB_V/config/manifests/metallb-native.yaml"

# The MetalLB IP range and L2 mode can be applied only after the MetalLB webhook (controller) is ready. The controller
# starts after the workers join, so a systemd job that keeps running after this script retries every 10 seconds until
# it succeeds (up to 30 minutes).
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
systemd-run --unit=k8slab-metallb-config --description="k8slab: apply MetalLB IP range and L2 mode" \
  --setenv=KUBECONFIG=/etc/kubernetes/admin.conf \
  /bin/bash -c 'for i in $(seq 1 180); do kubectl apply -f /etc/kubernetes/k8slab-metallb.yaml && exit 0; sleep 10; done; exit 1'

# ingress-nginx (IngressClass nginx, Service type LoadBalancer)
kubectl apply -f "https://raw.githubusercontent.com/kubernetes/ingress-nginx/controller-v$INGRESS_NGINX_V/deploy/static/provider/cloud/deploy.yaml"

# istio
curl -fsSL --retry 3 "https://github.com/istio/istio/releases/download/$ISTIO_V/istioctl-$ISTIO_V-linux-$ARCH.tar.gz" \
  | tar -xz -C /usr/local/bin istioctl
istioctl completion bash > /etc/bash_completion.d/istioctl
# - `istioctl install` waits until istiod is ready, and istiod can start only after a worker joins. So the same
#   manifests are generated and applied without waiting.
# - minimal profile: istiod only. Sidecar injection and PeerAuthentication need nothing else.
# - The default requests of istiod (500m CPU, 2 GiB memory) are too large for a lab node.
kubectl create namespace istio-system
istioctl manifest generate --set profile=minimal \
  --set values.pilot.resources.requests.cpu=100m \
  --set values.pilot.resources.requests.memory=256Mi \
  --set values.pilot.autoscaleEnabled=false > /tmp/istio.yaml
# The first apply can miss resources whose CRD was created in the same apply, so try twice
kubectl apply -f /tmp/istio.yaml || { sleep 5; kubectl apply -f /tmp/istio.yaml; }
rm -f /tmp/istio.yaml
echo "k8slab: Istio $ISTIO_V (minimal profile), ingress-nginx $INGRESS_NGINX_V"
