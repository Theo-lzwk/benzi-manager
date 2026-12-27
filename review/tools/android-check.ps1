#requires -Version 5.1
# Run as a child process with powershell.exe or pwsh. Discovery by default.
[CmdletBinding()]
param([string]$Sdk, [string]$Avd, [string]$TrialApk, [ValidateRange(1,1800)][int]$TimeoutSeconds=210, [switch]$Json)
$ErrorActionPreference='Stop'
$timer=[Diagnostics.Stopwatch]::StartNew()
$utf8=New-Object System.Text.UTF8Encoding($false)
$report=[ordered]@{
    schemaVersion=1
    scenario=$(if($TrialApk){'android.smoke'}else{'android.discover'})
    platform='android-emulator'
    status='FAIL'
    stage='discovery'
    runtime=$PSVersionTable.PSVersion.ToString()
    elapsedMs=0
    cleanup='not-started'
    checks=[ordered]@{}
    errorCode=$null
}
function Invoke-AndroidCheck {
    $root=(Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
    $cache=Join-Path $root 'data/cache/android-build'
    $local=Join-Path $root 'android/local.properties'
    if(Test-Path -LiteralPath $local){
        $localSdk=((Get-Content -LiteralPath $local | Where-Object { $_ -match '^\s*sdk\.dir\s*=' } | Select-Object -First 1) -replace '^\s*sdk\.dir\s*=\s*','') -replace '\\:',':' -replace '\\\\','\'
    }
    $candidates=if($Sdk){$Sdk}else{@($env:ANDROID_HOME,$env:ANDROID_SDK_ROOT,$localSdk,"$env:LOCALAPPDATA\Android\Sdk",'F:\Application\Android\sdk')}
    foreach($dir in $candidates){
        if(!$dir){continue}
        $hasAdb=Test-Path -LiteralPath "$dir/platform-tools/adb.exe"
        $hasEmu=Test-Path -LiteralPath "$dir/emulator/emulator.exe"
        Write-Host "SDK $dir adb=$hasAdb emulator=$hasEmu"
        if($hasAdb -and $hasEmu){$sdkRoot=(Resolve-Path -LiteralPath $dir).Path;break}
    }
    if(!$sdkRoot){throw 'No complete SDK found. Pass -Sdk <root>. Check platform-tools and emulator separately.'}
    $env:ANDROID_HOME=$env:ANDROID_SDK_ROOT=$sdkRoot
    $adb="$sdkRoot/platform-tools/adb.exe"
    $emu="$sdkRoot/emulator/emulator.exe"
    $aapt="$sdkRoot/build-tools/35.0.0/aapt.exe"
    $java="$cache/jdk17/bin/java.exe"
    $gradle="$cache/gradle-8.14.2/bin/gradle.bat"
    foreach($file in @($java,$gradle,$aapt,"$sdkRoot/platforms/android-35/android.jar")){
        Write-Host "Exists=$(Test-Path -LiteralPath $file) $file"
    }
    & $adb version
    if($LASTEXITCODE){throw 'adb version failed'}
    $emuInfo=@(& $emu -version)
    if($LASTEXITCODE){throw 'Emulator version failed'}
    Write-Host $emuInfo[0]
    $names=@(& $emu -list-avds)
    if($LASTEXITCODE){throw 'AVD enumeration failed'}
    Write-Host "AVDs: $($names -join ', ')"
    & $emu -accel-check
    $accel=$LASTEXITCODE
    $report.checks.acceleration=($accel -eq 0)
    $report.checks.aapt=(Test-Path -LiteralPath $aapt)
    $report.checks.cachedJava=(Test-Path -LiteralPath $java)
    $report.checks.cachedGradle=(Test-Path -LiteralPath $gradle)
    $report.stage='template'
    if(!$Avd -and $names.Count -eq 1){$Avd=$names[0]}
    if(!$Avd -or $names -notcontains $Avd -or $Avd -notmatch '^[a-zA-Z0-9_.-]+$'){throw 'Select an installed template with -Avd <name>'}
    $avdHome=if($env:ANDROID_AVD_HOME){$env:ANDROID_AVD_HOME}elseif($env:ANDROID_USER_HOME){"$env:ANDROID_USER_HOME/avd"}else{"$HOME/.android/avd"}
    $avdDir=(Get-Content -Encoding UTF8 -LiteralPath "$avdHome/$Avd.ini" | Where-Object {$_ -match '^path='} | Select-Object -First 1) -replace '^path=',''
    $config=Get-Content -Encoding UTF8 -LiteralPath "$avdDir/config.ini"
    $image=($config | Where-Object {$_ -match '^image\.sysdir\.1='}) -replace '^image\.sysdir\.1=',''
    if(!$image -or $image -notmatch '^system-images[\\/]' -or !(Test-Path -LiteralPath "$sdkRoot/$image/system.img")){throw 'Missing system image for selected AVD'}
    Write-Host "Template=$Avd image=$image"
    $report.checks.systemImage=$true
    if(!$TrialApk){Write-Host 'Discovery only. No device or APK test performed.';return}
    if($accel){throw 'Hardware acceleration check failed'}
    $report.stage='apk'
    if(!$report.checks.aapt){throw 'Missing SDK build-tools/35.0.0/aapt.exe'}
    $apk=Get-Item -LiteralPath $TrialApk
    if($apk.Extension -ne '.apk' -or !$apk.Length){throw 'Expected a local APK'}
    $port=5554
    $used=[Net.NetworkInformation.IPGlobalProperties]::GetIPGlobalProperties().GetActiveTcpListeners().Port
    while($port -le 5584 -and ($used -contains $port -or $used -contains ($port+1))){$port+=2}
    if($port -gt 5584){throw 'No free emulator port'}
    $serial="emulator-$port"
    $name="BenziSmoke_$([guid]::NewGuid().ToString('N'))"
    $tmp=Join-Path ([IO.Path]::GetTempPath()) $name
    $report.checks.webView='NOT_RUN'
    $pkg='com.benzi.manager.trial'
    # PS 5.1 can turn native stderr into a terminating error. Read both pipes
    # concurrently, decide by exit code and accept only simple arguments.
    function Invoke-TestAdb {
        $cli=New-Object System.Diagnostics.Process
        try {
            $info=$cli.StartInfo
            $info.FileName=$adb
            $info.UseShellExecute=$false
            $info.CreateNoWindow=$true
            $info.RedirectStandardOutput=$info.RedirectStandardError=$true
            $info.StandardOutputEncoding=$info.StandardErrorEncoding=$utf8
            $info.Arguments=(@('-s',$serial)+$args | ForEach-Object {
                if($_ -match '["\r\n]' -or $_ -match '\\$'){throw 'Unexpected ADB argument'}
                '"'+$_+'"'
            }) -join ' '
            if(!$cli.Start()){throw 'Cannot launch adb'}
            $stdout=$cli.StandardOutput.ReadToEndAsync()
            $stderr=$cli.StandardError.ReadToEndAsync()
            $limit=if($args[0] -eq 'install'){90000}else{15000}
            if(!$cli.WaitForExit($limit)){
                $cli.Kill()
                throw "ADB timeout at $($args[0])"
            }
            if(!$stdout.Wait(3000) -or !$stderr.Wait(3000)){throw 'ADB output timeout'}
            if($cli.ExitCode -ne 0){
                $reason=($stderr.Result + $stdout.Result).Trim()
                throw "ADB exit $($cli.ExitCode): $($reason.Substring(0,[Math]::Min(300,$reason.Length)))"
            }
            # Some Windows emulator consoles terminate lines with CR CR LF.
            $stdout.Result.Trim() -split '[\r\n]+'
        } finally {$cli.Dispose()}
    }
    function Test-OwnedEmulator {
        try {return ((Invoke-TestAdb emu avd name | Select-Object -First 1) -ceq $name)}
        catch {return $false}
    }
    $owned=$false
    $passed=$false
    $proc=$null
    try {
        $null=New-Item -ItemType Directory -Path $tmp
        $owned=$true
        $dir=New-Item -ItemType Directory -Path "$tmp/$name.avd"
        Copy-Item -LiteralPath $apk.FullName -Destination "$tmp/trial.apk"
        Push-Location -LiteralPath $tmp
        try {$manifest=@(& $aapt dump badging trial.apk)} finally {Pop-Location}
        if($LASTEXITCODE -or $manifest[0] -notmatch "^package: name='com\.benzi\.manager\.trial'"){throw 'Only the trial package is accepted'}
        $report.checks.apkSha256=(Get-FileHash -LiteralPath "$tmp/trial.apk").Hash
        Write-Host ($manifest[0] -split ' platformBuild')[0] $report.checks.apkSha256
        $report.stage='boot'
        $env:ANDROID_AVD_HOME=$tmp
        $target=$config | Where-Object {$_ -match '^target='}
        [IO.File]::WriteAllLines("$tmp/$name.ini",[string[]]@('avd.ini.encoding=UTF-8',"path=$($dir.FullName)",$target),$utf8)
        $safe=$config | Where-Object {$_ -match '^(abi.type|hw.cpu.arch|hw.lcd.(width|height|density)|tag.id|target|PlayStore.enabled|image.sysdir.1)='}
        $ini=@("AvdId=$name","avd.ini.displayname=$name",'hw.ramSize=2048','hw.keyboard=yes','hw.sdCard=no','hw.gpu.enabled=yes','disk.dataPartition.size=6G') + $safe
        [IO.File]::WriteAllLines("$dir/config.ini",[string[]]$ini,$utf8)
        $proc=Start-Process -FilePath $emu -ArgumentList @('-avd',$name,'-port',$port,'-no-window','-no-audio','-no-snapshot','-no-boot-anim','-gpu','software','-camera-back','none','-camera-front','none') -WindowStyle Hidden -PassThru -RedirectStandardOutput "$tmp/out.log" -RedirectStandardError "$tmp/err.log"
        $deadline=(Get-Date).AddSeconds($TimeoutSeconds)
        do {
            Start-Sleep -Seconds 3
            if($proc.HasExited -or (Get-Date) -gt $deadline){Get-Content "$tmp/out.log","$tmp/err.log" -Tail 6;throw 'Emulator exited or boot timed out'}
            try {$boot=Invoke-TestAdb shell getprop sys.boot_completed}
            catch {
                if($_.Exception.Message -notmatch 'offline|not found|no devices|still (booting|connecting)'){throw}
                $boot=$null
            }
        } until($boot -eq '1')
        if(!(Test-OwnedEmulator)){throw 'Unexpected emulator identity'}
        $report.checks.boot=$true
        $report.stage='install'
        $install=Invoke-TestAdb install -t "$tmp/trial.apk"
        if(!($install -match '^Success$')){throw 'No ADB installation confirmation'}
        $report.checks.install=$true
        $report.stage='activity'
        $activity="$pkg/com.benzi.manager.ServerListActivity"
        $launch=Invoke-TestAdb shell am start -W -n $activity
        if(!($launch -match 'Status: ok')){throw "Launch failed: $launch"}
        $readyBy=(Get-Date).AddSeconds(20)
        do {
            Start-Sleep -Seconds 1
            $resumed=Invoke-TestAdb shell dumpsys activity activities | Where-Object {$_ -match 'ResumedActivity|topResumedActivity' -and $_.Contains($activity)}
        } until($resumed -or (Get-Date) -gt $readyBy)
        if(!$resumed){throw 'Trial app not resumed'}
        $report.checks.serverListResumed=$true
        $passed=$true
    } finally {
        if($passed){$report.stage='cleanup'}
        if($owned){$report.cleanup='incomplete'}
        if($proc -and !$proc.HasExited){
            $stopBy=(Get-Date).AddSeconds(15)
            do {
                if(Test-OwnedEmulator){Invoke-TestAdb emu kill | Out-Null;break}
                Start-Sleep -Seconds 1
            } until($proc.HasExited -or (Get-Date) -gt $stopBy)
            if(!$proc.WaitForExit(25000) -and !$Json){Write-Warning "Emulator still running. Preserved $tmp"}
        }
        if($proc -and !$proc.HasExited){throw "Cleanup pending for isolated AVD $name"}
        if($owned -and (Test-Path -LiteralPath $tmp)){
            $actual=(Resolve-Path -LiteralPath $tmp).Path
            if($actual -eq [IO.Path]::GetFullPath($tmp) -and (Split-Path $actual -Leaf) -eq $name){
                # Windows emulator shutdown helper can inherit the log handles for 20s.
                for($retry=0; $retry -le 18; $retry++){
                    try {Remove-Item -LiteralPath $actual -Recurse -Force -ErrorAction Stop;break}
                    catch [System.IO.IOException] {if($retry -eq 18){throw};Start-Sleep -Seconds 2}
                }
            }
            if(Test-Path -LiteralPath $tmp){throw "Cleanup incomplete: $tmp"}
        }
        if($owned){$report.cleanup='ok'}
    }
    if($passed){Write-Host 'PASS: isolated emulator boot, trial install, ServerListActivity resumed, cleanup. WebView and gestures untested.'}
}
try {
    if($Json){Invoke-AndroidCheck 6>$null | Out-Null}else{Invoke-AndroidCheck}
    $report.status='PASS'
    $report.stage='complete'
} catch {
    $report.errorCode='android.'+$report.stage
    if(!$Json){[Console]::Error.WriteLine($_.Exception.Message)}
} finally {
    $report.elapsedMs=$timer.ElapsedMilliseconds
    if($Json){$report | ConvertTo-Json -Depth 5 -Compress}
}
if($report.status -ne 'PASS'){exit 1}
