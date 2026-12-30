# Third-party notices

k8slab is released under the MIT License (see [LICENSE](LICENSE)). This file lists what comes from other projects.

## Vagrant

https://github.com/hashicorp/vagrant

k8slab sends some of the same shell commands to the VM as Vagrant and follows some of its output and file formats, so that labs written for Vagrant work the same way. The behavior was matched against Vagrant 2.4.9. The same text is in Vagrant v2.3.7 and in the main branch at commit `747762783149cb6fe3bd6480970b5b1e660be5e5`, both under the MIT License, and k8slab uses it under that license.

| In k8slab | From Vagrant |
|---|---|
| `src/guest.rs`: host name and `/etc/hosts` | `lib/vagrant/util/guest_hosts.rb`, `plugins/guests/debian/cap/change_host_name.rb` |
| `src/guest.rs`: static IP address with netplan | `plugins/guests/debian/cap/configure_networks.rb` |
| `src/guest.rs`: running a command and skipping login output | `plugins/communicators/ssh/communicator.rb` |
| `src/guest.rs`: provisioning scripts, guest paths, power off | `plugins/provisioners/shell/provisioner.rb`, `plugins/guests/linux/cap/shell_expand_guest_path.rb`, `plugins/guests/linux/cap/halt.rb` |
| `src/sshcmd.rs`: options for the `ssh` client | `lib/vagrant/util/ssh.rb` |
| `src/manage.rs`: layout of `status` | `templates/locales/en.yml` |
| `src/boxes.rs`: names of the box folders | `lib/vagrant/box_collection.rb` |
| `tests/fixtures/`, `tests/golden/`: comments written by `vagrant init` | `templates/commands/init/Vagrantfile.erb` |

```
Copyright (c) 2010 HashiCorp, Inc.
Copyright IBM Corp. 2010, 2025
Copyright IBM Corp. 2026

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.
```

## Rust crates and the Rust standard library

The k8slab executables contain Rust crates and parts of the Rust standard library. The copyright notices and license texts of the crates are in [THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt). Those of the standard library are in `RUST-STD-COPYRIGHT.html` in each release archive.

## Trademarks

Vagrant is a trademark of HashiCorp. VirtualBox is a trademark of Oracle and/or its affiliates. k8slab is an independent project. It is not affiliated with, endorsed by, or sponsored by HashiCorp, IBM, or Oracle. These names are used only to describe compatibility.
