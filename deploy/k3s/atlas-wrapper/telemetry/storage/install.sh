#!/usr/bin/env bash
set -euo pipefail
umask 077
[[ $EUID == 0 && $(hostname -s) == k3s-atlas && $(uname -m) == aarch64 ]]
cd -- "$(dirname -- "$0")"
k() { k3s kubectl "$@"; }
[[ $(k -n atlas-wrapper get deploy backend -o 'jsonpath={.spec.template.spec.serviceAccountName}') == atlas-cd-observer ]]
systemd-analyze verify "$PWD/atlas-node-storage.service" "$PWD/atlas-node-storage.timer"
k apply --server-side --field-manager=atlas-node-storage-rbac --dry-run=server -f rbac.yaml -o name
python3 ./collect.py
k apply --server-side --field-manager=atlas-node-storage-rbac -f rbac.yaml -o name
k -n atlas-wrapper --as=system:serviceaccount:atlas-wrapper:atlas-cd-observer get configmap atlas-node-storage -o name
install -d -m 0755 /usr/local/libexec
install -m 0755 collect.py /usr/local/libexec/atlas-node-storage.py
install -m 0644 atlas-node-storage.{service,timer} /etc/systemd/system/
systemctl daemon-reload
systemctl enable --now atlas-node-storage.timer
systemctl list-timers --all atlas-node-storage.timer --no-pager
