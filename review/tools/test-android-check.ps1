#requires -Version 5.1
# Offline regression checks. Only an explicit APK opts in to creating an AVD.
[CmdletBinding()]
param([string]$TrialApk,[string]$Sdk,[string]$Avd,[switch]$Both)
$ErrorActionPreference='Stop'
$entry=Join-Path $PSScriptRoot 'android-check.ps1'
$hosts=if($Both){'powershell.exe','pwsh.exe'}else{(Get-Process -Id $PID).Path}
$common=@()
if($Sdk){$common+=@('-Sdk',$Sdk)}
if($Avd){$common+=@('-Avd',$Avd)}
function Test-AndroidResult([string]$ExpectedStage,[string[]]$Options,[string]$Scenario){
    $lines=@(& $exe -NoProfile -File $entry -Json @Options)
    $exit=$LASTEXITCODE
    if($lines.Count -ne 1){throw "Expected one report from $exe"}
    $r=$lines[0] | ConvertFrom-Json
    $success=$ExpectedStage -eq 'complete'
    if($r.schemaVersion -ne 1 -or $r.scenario -ne $Scenario -or $r.stage -ne $ExpectedStage -or
       ($success -and ($exit -ne 0 -or $r.status -ne 'PASS')) -or
       (!$success -and ($exit -eq 0 -or $r.status -ne 'FAIL' -or !$r.errorCode))){
        throw "Unexpected result ($exit): $lines"
    }
    if($success -and $Scenario -eq 'android.smoke' -and
       (!$r.checks.boot -or !$r.checks.install -or !$r.checks.serverListResumed -or
        $r.cleanup -ne 'ok' -or $r.checks.webView -ne 'NOT_RUN')){
        throw "Missing smoke evidence: $lines"
    }
    Write-Host "PASS PS $($r.runtime) $Scenario expected=$ExpectedStage elapsedMs=$($r.elapsedMs)"
}
foreach($hostName in $hosts){
    $exe=(Get-Command $hostName -CommandType Application -ErrorAction Stop).Source
    $missing=Join-Path $PSScriptRoot ([guid]::NewGuid().ToString('N'))
    Test-AndroidResult discovery @('-Sdk',$missing) android.discover
    Test-AndroidResult complete $common android.discover
    Test-AndroidResult apk ($common+@('-TrialApk',"$missing.apk")) android.smoke
    if($TrialApk){
        Test-AndroidResult complete ($common+@('-TrialApk',$TrialApk)) android.smoke
    }
}
