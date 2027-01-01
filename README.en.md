# k8slab

[한국어](README.md)

k8slab builds Kubernetes labs on VirtualBox. It reads the Vagrantfiles of the sysnet4admin Kubernetes lectures and books as
they are, so you do not need Vagrant. It is a single executable for Windows and macOS. In a folder without a config file,
`k8slab up` builds a 4-node Kubernetes lab with the latest verified versions.

```bash
k8slab up        # same as vagrant up; in a folder without a config file it builds the default lab
k8slab halt
k8slab destroy
```

The full documentation (k8slabfile format, converting Vagrantfiles, Windows notes) is in Korean in [README.md](README.md).

## Install

VirtualBox 7.1 or later is required. Vagrant is not.

```bash
# macOS (Terminal)
curl -fsSL https://k8slab.kuberneteslab.dev/install.sh | sh
```

```powershell
# Windows (PowerShell)
irm https://k8slab.kuberneteslab.dev/install.ps1 | iex
```

The installer puts the executable in `~/.k8slab/bin` (`%USERPROFILE%\.k8slab\bin` on Windows) and adds it to PATH. It does
not need administrator rights. Open a new terminal to use `k8slab`. Run the same command again to update. To install a
specific version, set `K8SLAB_VERSION` (for example `K8SLAB_VERSION=v0.1.2`).

The executables are not code-signed. The install command is not blocked, but a file downloaded with a browser can be:
on Windows choose "More info" and "Run" in the SmartScreen window, on macOS run
`xattr -d com.apple.quarantine <folder>/k8slab`.

## Quick start

Default lab: run `k8slab up` in an empty folder and answer `y`.

```bash
mkdir my-lab && cd my-lab
k8slab up              # 1 control plane and 3 workers, 10 GB of memory
k8slab ssh cp-k8s
sudo -i
kubectl get nodes
```

Run `k8slab` commands in the lab folder. If you open a new terminal, go to that folder first.

With the box already downloaded, it took about 2.5 minutes on an Apple Silicon Mac (M2) and about 8 minutes on a Windows PC
(Core i3-7100U), or about 17 minutes on the same PC with the Windows hypervisor on. The lab has Calico, MetalLB (LoadBalancer IPs 192.168.1.11 to
192.168.1.99, reachable from your computer), Gateway API with NGINX Gateway Fabric, an NFS StorageClass, Metrics Server and
Helm. Kubernetes and containerd get the newest patch of the minor version at install time. The default lab uses the same
IPs as the lecture labs, so do not run both at the same time.

Exam practice labs (k8slab 0.3.0 or later): run `k8slab up cks`, `k8slab up ckad` or `k8slab up cka` in an empty folder. Each builds a 3-node cluster on the
Kubernetes version of the current exam (1.37). The cks lab (10 GB of memory) has Cilium, Istio, Falco, kube-bench, Trivy,
bom, kubesec, KubeLinter, ingress-nginx, Docker on one worker, and one worker with Kubernetes one patch behind for upgrade
practice. The ckad lab (8 GB) is the default lab with two workers plus ingress-nginx, Podman and yq. The cka lab (8 GB) is
the default lab with two workers, every node one Kubernetes patch behind for upgrade practice, plus ingress-nginx, etcdctl
and etcdutl. They contain no exam questions. All labs use the same IPs, so run one at a time.

In every k8slab lab, containerd looks for Docker Hub images on Google's mirror (`mirror.gcr.io`) first and falls back to
Docker Hub. Without an account, Docker Hub allows 100 pulls an hour for each IP address, which a classroom can use up. To
turn this off, delete `/etc/containerd/certs.d/docker.io/hosts.toml` on each node.

Lecture labs: in a folder with a Vagrantfile, run `k8slab` where the lecture says `vagrant`.

```bash
cd _Lecture_k8s_starter.kit/ch2/2.4
k8slab up
```

## Commands

```bash
k8slab up [name...] [--no-provision]      # create, boot and provision the VMs (provisioning runs once)
k8slab up cks                             # in an empty folder: create an exam practice lab (cks, ckad or cka)
k8slab up --update                        # default and exam labs: switch to the latest verified configuration, then create
k8slab init [lab]                         # write a lab's k8slabfile and scripts without creating VMs (default, cks, ckad, cka)
k8slab status [name...]
k8slab ssh <name> [-c "command"]
k8slab halt [name...] [-f]
k8slab destroy [name...] [-f]
k8slab snapshot save [name] <snapshot> [-f]
k8slab snapshot restore [name] <snapshot> [--no-provision] [--no-start]
k8slab snapshot list [name...]
k8slab convert [--check]                  # turn the Vagrantfile in this folder into a k8slabfile
```

`up` shows each finished step with its time and, at the bottom, the current step, its last 3 output lines and the overall
progress. The full script output goes to `.k8slab/logs/` in the lab folder. Set `K8SLAB_PROGRESS=plain` to print every
line instead.

If you stop `up` with Ctrl-C or a script fails, fix the cause and run `k8slab up` again. A node whose provisioning did not
finish is recreated and provisioned from the start, and finished nodes are kept (0.2.2 and later).

On Windows, Windows Terminal is recommended. In the Windows 10 PowerShell and Command Prompt windows, clicking inside the
window normally pauses the running program. k8slab turns this off while `up`, `halt` and `snapshot restore` run (0.2.4 and
later), so you cannot select text with the mouse until they finish.

## Supported

- Box: `sysnet4admin/Ubuntu-k8s`
- Hypervisor: VirtualBox 7.1 or later
- Host: Windows, macOS (Apple Silicon, Intel)

## License

k8slab is released under the MIT License ([LICENSE](LICENSE)). So that labs written for Vagrant work the same way, some of the
shell commands it runs inside the VM are taken from Vagrant as they are. The sources and copyright notices are in
[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).

Vagrant is a trademark of HashiCorp and VirtualBox is a trademark of Oracle. k8slab is an independent project that is not
affiliated with HashiCorp, IBM, or Oracle.

***

[Linux Foundation certification discount codes](https://promo.kuberneteslab.dev/en/) (CKA, CKAD, CKS, and more)
