#!/usr/bin/env bash
# Run on an authorized Buildx builder with NAS CA trust and Docker login.
set -euo pipefail
cd "$(dirname "$0")"
[[ -d backend ]] || { echo 'Ejecutar desde el kit extraído.' >&2; exit 1; }
tag="10.10.10.10:5000/atlas/backend:cd-pilot-$(date -u +%Y%m%d%H%M%S)-$(openssl rand -hex 4)"
docker buildx build --platform linux/arm64 --provenance=false --sbom=false --pull \
  --tag "$tag" --metadata-file backend-build.json --push backend
digest=$(jq -er '."containerimage.digest" | select(test("^sha256:[0-9a-f]{64}$"))' backend-build.json)
ref="${tag%:*}@$digest"
[[ $(docker buildx imagetools inspect --format '{{json .Image}}' "$ref" | jq -r '.os+"/"+.architecture') == linux/arm64 ]]
printf '%s\n' "$ref" > backend.ref
cat backend.ref
