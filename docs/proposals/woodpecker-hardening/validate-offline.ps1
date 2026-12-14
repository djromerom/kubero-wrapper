param([switch]$Prepare)
$ErrorActionPreference = 'Stop'
$toolImage = 'golang@sha256:ecb67f987aa1a57794c91d19ade7ae0209f2f0f5496aaef9e6ae85ddf92d02ab'
$source = $PSScriptRoot
# Linux volumes avoid slow Go cache traversal over Docker Desktop's Windows 9p mounts.
$modules = 'atlas-native-admission-modules-v0372'
$buildCache = 'atlas-native-admission-build-v0372'
$network = 'none'
$command = @('go','test','-mod=readonly','-count=1','-v','./...')
$sourceMode = ',readonly'
$extraEnv = @('--env','GOPROXY=off','--env','GOSUMDB=off')
if ($Prepare) {
    $network = 'bridge'
    $command = @('go','mod','download')
    $sourceMode = ''
    $extraEnv = @()
}
# Network is only for public dependencies. No Kubernetes client or kubeconfig.
docker run --rm --pull=never --network=$network --read-only --cpus=4 --memory=3g --cap-drop=ALL --security-opt no-new-privileges --tmpfs /tmp:rw,exec,nosuid,size=2g --mount "type=bind,source=$source,target=/src$sourceMode" --mount "type=volume,source=$modules,target=/go/pkg/mod" --mount "type=volume,source=$buildCache,target=/root/.cache/go-build" --env GOPATH=/tmp/go --env GOMODCACHE=/go/pkg/mod @extraEnv -w /src/tests/native $toolImage @command
if ($LASTEXITCODE -ne 0) { throw 'Native admission validation/preparation failed.' }
