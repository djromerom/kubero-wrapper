param([string]$PythonImage = 'atlas/ci-config-test:local')
$ErrorActionPreference = 'Stop'
$proofDir = $PSScriptRoot
$repoRoot = (Resolve-Path (Join-Path $proofDir '../../..')).Path
$resultDir = Join-Path $repoRoot '.local/oci-channel-export'
$contextDir = Join-Path $resultDir 'context'
New-Item -ItemType Directory -Force $contextDir | Out-Null
Copy-Item -LiteralPath (Join-Path $proofDir 'Dockerfile.fixture') -Destination (Join-Path $contextDir 'Dockerfile')
Copy-Item -LiteralPath (Join-Path $proofDir 'index.html') -Destination (Join-Path $contextDir 'index.html')

# Requires a preinstalled image with python3; no package/image download here.
docker image inspect $PythonImage --format '{{.Id}}'
if ($LASTEXITCODE -ne 0) { throw 'Provide a preinstalled image containing python3 with -PythonImage.' }
docker run --rm --pull=never --network=none --read-only --cap-drop=ALL --cap-add=SETUID --cap-add=SETGID --security-opt no-new-privileges --tmpfs /tmp:rw,nosuid,nodev,size=64m --mount "type=bind,source=$proofDir,target=/proof,readonly" --entrypoint python3 $PythonImage -B -m unittest discover -s /proof -v
if ($LASTEXITCODE -ne 0) { throw 'Channel proof tests failed.' }

docker buildx build --network=none --platform linux/arm64 --provenance=false --output "type=oci,dest=$resultDir/image.tar" $contextDir
if ($LASTEXITCODE -ne 0) { throw 'Local OCI export failed.' }
docker run --rm --pull=never --network=none --read-only --cap-drop=ALL --security-opt no-new-privileges --mount "type=bind,source=$proofDir,target=/proof,readonly" --mount "type=bind,source=$resultDir,target=/artifacts,readonly" --entrypoint python3 $PythonImage -B /proof/channel.py /artifacts/image.tar
if ($LASTEXITCODE -ne 0) { throw 'Real OCI validation failed.' }
Write-Output 'Proof complete: collected/validated only; nothing published or deployed.'
