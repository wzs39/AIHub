param(
    [switch]$Build,
    [switch]$ImportLocalAuth,
    [switch]$Check,
    [switch]$CheckModels,
    [switch]$ResearchOnly
)
$ErrorActionPreference = 'Stop'
$state = Join-Path $env:LOCALAPPDATA 'AIHubLite/swarm'
$python = (Get-Command python.exe).Source
New-Item -ItemType Directory -Force -Path $state | Out-Null
if ($Build) {
    & docker build -t aihub-swarm:1 $PSScriptRoot
    if ($LASTEXITCODE) { throw 'Worker image build failed.' }
}
if ($ImportLocalAuth) {
    foreach ($engine in 'codex','gemini') {
        $relative = if ($engine -eq 'codex') { '.codex/auth.json' } else { '.gemini/oauth_creds.json' }
        $source = Join-Path $env:USERPROFILE $relative
        if (!(Test-Path -LiteralPath $source -PathType Leaf)) { continue }
        $profile = Join-Path $state "profiles/$engine"
        New-Item -ItemType Directory -Force -Path $profile | Out-Null
        $target = Join-Path $profile (Split-Path -Leaf $source)
        if (!(Test-Path -LiteralPath $target)) {
            Copy-Item -LiteralPath $source -Destination $target
        }
    }
}
if ($Check -or $CheckModels) {
    $argsForCheck = @((Join-Path $PSScriptRoot 'check.py'), '--state', $state)
    if ($CheckModels) { $argsForCheck += '--models' }
    & $python @argsForCheck
    if ($LASTEXITCODE) { throw 'One or more environment checks failed.' }
    return
}
$config = Join-Path $state 'service.json'
if (Test-Path -LiteralPath $config) {
    $record = Get-Content -LiteralPath $config -Raw | ConvertFrom-Json
    try {
        $health = Invoke-RestMethod 'http://127.0.0.1:48264/health' -TimeoutSec 2 -Headers @{Authorization = "Bearer $($record.token)"}
        if ($health.ok) {
            Write-Output 'AIHub Swarm is already running on 127.0.0.1:48264.'
            return
        }
    } catch { }
}
if (!$ResearchOnly) {
    $workerImage = if ($env:AIHUB_SWARM_IMAGE) { $env:AIHUB_SWARM_IMAGE } else { 'aihub-swarm:1' }
    & docker image inspect $workerImage --format '{{.Id}}' | Out-Null
    if ($LASTEXITCODE) { throw 'Worker image is missing. Run start.ps1 -Build.' }
}
$script = Join-Path $PSScriptRoot 'service.py'
$service = Start-Process -FilePath $python -ArgumentList "-u `"$script`" --state `"$state`"" `
    -WindowStyle Hidden -PassThru -RedirectStandardOutput (Join-Path $state 'service.stdout.log') `
    -RedirectStandardError (Join-Path $state 'service.stderr.log')
for ($attempt = 0; $attempt -lt 20; $attempt++) {
    if ($service.HasExited) { throw 'AIHub Swarm exited. Check service.stderr.log in the swarm state directory.' }
    if (Test-Path -LiteralPath $config) {
        $record = Get-Content -LiteralPath $config -Raw | ConvertFrom-Json
        if ($record.pid -eq $service.Id) {
            Write-Output "AIHub Swarm is listening on 127.0.0.1:48264 (PID $($service.Id))."
            return
        }
    }
    Start-Sleep -Milliseconds 250
}
throw 'AIHub Swarm did not become ready. Check service.stderr.log in the swarm state directory.'
