# One-shot protection if the parent exits during a quota wait. No periodic trigger.
param(
    [Parameter(Mandatory)][ValidatePattern('^T-P[0-9]+-[0-9A-Za-z_-]+$')][string]$Task,
    [Parameter(Mandatory)][long]$Epoch,
    [switch]$DryRun
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$when = [DateTimeOffset]::FromUnixTimeSeconds($Epoch).LocalDateTime
if ($when -le (Get-Date)) { exit 0 }
if (!$env:BENZI_QUEUE_ARGS -or !$env:BENZI_QUEUE_PYTHON) { throw 'Missing queue parameters' }
$action = New-ScheduledTaskAction -Execute $env:BENZI_QUEUE_PYTHON -Argument $env:BENZI_QUEUE_ARGS -WorkingDirectory $root
$trigger = New-ScheduledTaskTrigger -Once -At $when
$trigger.EndBoundary = $when.AddDays(1).ToString('s')
$settings = New-ScheduledTaskSettingsSet -StartWhenAvailable -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -DeleteExpiredTaskAfter (New-TimeSpan -Minutes 5) -ExecutionTimeLimit ([TimeSpan]::Zero)
$name = "Benzi-Resume-$Task-$Epoch"
if ($DryRun) { Write-Output "$name $($trigger.StartBoundary) $($action.Arguments)"; exit 0 }
$user = [System.Security.Principal.WindowsIdentity]::GetCurrent().Name
$principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Limited
Register-ScheduledTask -TaskName $name -Action $action -Trigger $trigger -Settings $settings -Principal $principal -Force | Out-Null
Write-Output "$name $($trigger.StartBoundary)"
