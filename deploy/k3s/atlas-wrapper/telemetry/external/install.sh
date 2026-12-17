#!/usr/bin/env bash
set -euo pipefail
umask 077
[[ $EUID == 0 && $(hostname -s) == k3s-atlas ]]
cd -- "$(dirname -- "$0")"
k() { k3s kubectl "$@"; }
# El Wrapper ya puede leer el ConfigMap (telemetry/storage/rbac.yaml); no se conceden permisos nuevos.
k -n atlas-wrapper --as=system:serviceaccount:atlas-wrapper:atlas-cd-observer get configmap atlas-node-storage -o name
systemd-analyze verify "$PWD/atlas-external-storage.service" "$PWD/atlas-external-storage.timer"
python3 ./collect.py || true
install -d -m 0755 /usr/local/libexec
install -m 0755 collect.py /usr/local/libexec/atlas-external-storage.py
install -m 0644 atlas-external-storage.{service,timer} /etc/systemd/system/
systemctl daemon-reload
systemctl enable --now atlas-external-storage.timer
systemctl list-timers --all atlas-external-storage.timer --no-pager
