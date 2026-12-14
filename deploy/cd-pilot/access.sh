#!/usr/bin/env bash
# Use files provisioned on Atlas outside the kit. Create names exclusively reserved for this pilot.
set -euo pipefail
umask 077
: "${NAS_AUTH:?ruta absoluta a dockerconfigjson exclusivamente de lectura}" "${NAS_CA:?ruta a la CA PEM del NAS}"
cd "$(dirname "$0")"
tmp=$(mktemp -d)
trap 'rm -f -- "$tmp/username" "$tmp/password"; rmdir "$tmp"' EXIT
python3 - "$NAS_AUTH" "$tmp" <<'PY'
import base64,json,pathlib,sys
auth=json.loads(pathlib.Path(sys.argv[1]).read_text())['auths']
if set(auth)!={'10.10.10.10:5000'}: sys.exit('Se requiere una credencial dedicada sólo al NAS')
user,sep,password=base64.b64decode(auth['10.10.10.10:5000']['auth'],validate=True).partition(b':')
if not (user and sep and password): sys.exit('Basic de lectura no válido')
for name,value in [('username',user),('password',password)]: (pathlib.Path(sys.argv[2])/name).write_bytes(value)
PY
case "${1:-}" in
backend)
  kubectl -n atlas-wrapper create secret generic atlas-cd-pilot-reader --from-file=username="$tmp/username" --from-file=password="$tmp/password" --from-file=ca.crt="$NAS_CA"
  ;;
target)
  ns=atlas-cd-piloto-production
  kubectl wait --for=create namespace/"$ns" --timeout=180s
  kubectl wait --for=jsonpath='{.status.phase}'=Active namespace/"$ns" --timeout=60s
  kubectl apply --dry-run=server -f app-account.yaml
  existing=$(kubectl -n "$ns" get serviceaccount atlas-cd-pilot-app --ignore-not-found -o name)
  if [[ -z "$existing" ]]; then kubectl create -f app-account.yaml; fi
  [[ $(kubectl -n "$ns" get sa atlas-cd-pilot-app -o jsonpath='{.automountServiceAccountToken}') == false ]]
  app_groups=(--as="system:serviceaccount:$ns:atlas-cd-pilot-app" --as-group=system:authenticated --as-group=system:serviceaccounts --as-group="system:serviceaccounts:$ns")
  for v in patch update; do
    [[ $(kubectl auth can-i "$v" kuberoapps.application.kubero.dev -n "$ns" "${app_groups[@]}") == no ]]
  done
  [[ $(kubectl auth can-i get secrets -n "$ns" "${app_groups[@]}") == no ]]
  kubectl apply --dry-run=server -f observer.yaml
  kubectl apply -f observer.yaml
  sa=system:serviceaccount:atlas-wrapper:atlas-cd-observer
  groups=(--as="$sa" --as-group=system:authenticated --as-group=system:serviceaccounts --as-group=system:serviceaccounts:atlas-wrapper)
  for r in deployments.apps services ingresses.networking.k8s.io; do kubectl auth can-i get "$r" -n "$ns" "${groups[@]}" | grep -qx yes; done
  for r in replicasets.apps pods endpointslices.discovery.k8s.io; do kubectl auth can-i list "$r" -n "$ns" "${groups[@]}" | grep -qx yes; done
  [[ $(kubectl auth can-i get secrets -n "$ns" "${groups[@]}") == no ]]
  [[ $(kubectl auth can-i create deployments.apps -n "$ns" "${groups[@]}") == no ]]
  [[ $(kubectl auth can-i list pods -n default "${groups[@]}") == no ]]
  kubectl -n "$ns" create secret generic atlas-cd-pilot-pull --type=kubernetes.io/dockerconfigjson --from-file=.dockerconfigjson="$NAS_AUTH"
  ;;
*) echo 'Uso: bash access.sh backend|target' >&2; exit 2;;
esac
