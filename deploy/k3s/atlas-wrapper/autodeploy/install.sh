#!/usr/bin/env bash
set -euo pipefail
umask 077
[[ $EUID == 0 && $(hostname -s) == k3s-atlas && $(uname -m) == aarch64 ]]
cd -- "$(dirname -- "$0")"
for command in systemctl systemd-analyze python3 git tar curl docker skopeo k3s; do
  command -v "$command" >/dev/null
done
systemctl is-active --quiet k3s
systemctl is-active --quiet docker
docker info --format '{{.Architecture}}'
systemd-analyze verify "$PWD/atlas-wrapper-release.service" "$PWD/atlas-wrapper-release.timer"
export HOME=/root
python3 ./update.py --check
old_timer=atlas-wrapper-frontend.timer
old_active=false
if systemctl is-active --quiet "$old_timer"; then
  old_active=true
  systemctl stop "$old_timer"
fi
trap 'if $old_active; then systemctl start "$old_timer"; fi' EXIT
for service in atlas-wrapper-frontend.service atlas-wrapper-release.service; do
  case $(systemctl show --property=ActiveState --value "$service") in
    inactive|failed) ;;
    *) echo "Actualización en curso en $service" >&2; exit 1 ;;
  esac
done
if [[ -e /var/lib/atlas-wrapper-frontend/pending.json ]]; then
  echo 'El actualizador anterior tiene un despliegue pendiente.' >&2
  exit 1
fi
install -d -m 0755 /usr/local/libexec
install -m 0755 update.py /usr/local/libexec/atlas-wrapper-release.py
install -m 0644 atlas-wrapper-release.{service,timer} /etc/systemd/system/
systemctl daemon-reload
systemctl enable --now atlas-wrapper-release.timer
if [[ $(systemctl is-enabled "$old_timer" 2>/dev/null || true) == enabled ]]; then
  systemctl disable "$old_timer"
fi
trap - EXIT
systemctl list-timers --all atlas-wrapper-release.timer --no-pager
