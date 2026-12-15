param([switch]$Rollback,[switch]$DebugBuild)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
$dist=Join-Path $PSScriptRoot 'dist'
[IO.Directory]::CreateDirectory($dist) | Out-Null
$exe=Join-Path $dist 'AIHub.exe'
$backup=Join-Path $dist 'AIHub.previous.exe'
if(Get-Process -Name AIHub -ErrorAction SilentlyContinue | Where-Object Path -eq $exe){throw 'Exit AIHub before updating.'}
if($Rollback){
 if(!(Test-Path $backup)){throw 'No previous build.'}
 [IO.File]::Replace($backup,$exe,(Join-Path $dist 'AIHub.reverted.exe'))
 return
}
$profile = if($DebugBuild){'debug'}else{'release'}
if($DebugBuild){cargo build --locked}else{cargo build --release --locked}
if($LASTEXITCODE){throw 'Build failed; installed application unchanged.'}
$target=(cargo metadata --format-version 1 --no-deps | ConvertFrom-Json).target_directory
$stage=Join-Path $dist 'AIHub.stage.exe'
Copy-Item -LiteralPath (Join-Path $target "$profile/aihub-lite.exe") -Destination $stage
if(Test-Path $exe){[IO.File]::Replace($stage,$exe,$backup)}
else{[IO.File]::Move($stage,$exe)}
Write-Output $exe
