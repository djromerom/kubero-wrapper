#!/usr/bin/env bash
# Issue only on Atlas, immediately before an authorized pilot retry.
set -euo pipefail
ns=atlas-cd-piloto-production
sa=atlas-cd-pilot-writer
as=(--as="system:serviceaccount:$ns:$sa" --as-group=system:authenticated
    --as-group=system:serviceaccounts --as-group="system:serviceaccounts:$ns")
for verb in get update; do
  kubectl auth can-i "$verb" kuberoapps.application.kubero.dev/piloto-cd -n "$ns" "${as[@]}" | grep -qx yes
done
for resource in kuberoapps.application.kubero.dev/other secrets; do
  [[ $(kubectl auth can-i update "$resource" -n "$ns" "${as[@]}") == no ]]
done
K=(kubectl -n atlas-wrapper)
[[ $("${K[@]}" get deploy backend -o jsonpath='{.spec.replicas}/{.status.readyReplicas}') == 1/1 ]]
[[ $("${K[@]}" exec deploy/backend -c backend -- printenv ATLAS_CD_PILOT_PROJECT) == "${PROJECT:?exportar PROJECT}" ]]
kubectl -n "$ns" create token "$sa" --duration=10m |
  "${K[@]}" exec -i deploy/backend -c backend -- sh -eu -c '
    umask 077
    dir=/tmp/atlas-cd-pilot-writer
    mkdir -p -m 700 "$dir"
    test ! -L "$dir"
    test "$(stat -c "%u:%a" "$dir")" = "$(id -u):700"
    tmp=$(mktemp "$dir/token.XXXXXX")
    trap '\''rm -f "$tmp"'\'' EXIT
    cat > "$tmp"
    test -s "$tmp"
    mv -T "$tmp" "$dir/token"
  '
