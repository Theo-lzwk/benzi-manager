# PowerShell 5.1: keep output independent of the script file encoding.
$failed = $false
function Report($ok, $name, $detail) {
    if ($ok) { $mark = [char]0x2714 } else { $mark = [char]0x2718; $script:failed = $true }
    Write-Host "$mark $name : $detail"
}
function Command-Version($name) {
    try {
        $command = Get-Command $name -ErrorAction Stop
        $output = & $command.Source --version 2>&1
        if ($LASTEXITCODE -ne 0) { throw "exit $LASTEXITCODE" }
        return [string]($output | Select-Object -First 1)
    } catch { return $null }
}
foreach ($name in @('rustc', 'cargo', 'rustup', 'node', 'pnpm')) {
    $version = Command-Version $name
    $ok = $null -ne $version
    if ($name -eq 'node' -and $ok) {
        $match = [regex]::Match($version, '^v?(\d+)')
        $ok = $match.Success -and ([int]$match.Groups[1].Value -ge 24)
    }
    Report $ok $name $(if ($version) { $version } else { 'unavailable' })
}
try {
    $default = & rustup default 2>&1
    $ok = $LASTEXITCODE -eq 0 -and ($default -match 'msvc')
    Report $ok 'Rust default toolchain' ($default -join ' ')
} catch { Report $false 'Rust default toolchain' 'unavailable' }
try {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (-not (Test-Path -LiteralPath $vswhere -PathType Leaf)) { throw 'vswhere unavailable' }
    $links = @(& $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -find 'VC\Tools\MSVC\**\bin\Hostx64\x64\link.exe')
    if ($LASTEXITCODE -ne 0 -or $links.Count -eq 0) { throw 'link.exe not found' }
    $linkVersion = (Get-Item -LiteralPath $links[0]).VersionInfo.FileVersion
    Report $true 'MSVC link.exe' $linkVersion
} catch { Report $false 'MSVC link.exe' $_.Exception.Message }
$webVersion = $null
foreach ($base in @('HKLM:\SOFTWARE\Microsoft\EdgeUpdate\Clients', 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients', 'HKCU:\SOFTWARE\Microsoft\EdgeUpdate\Clients')) {
    $key = Join-Path $base '{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}'
    $item = Get-ItemProperty -LiteralPath $key -ErrorAction SilentlyContinue
    if ($item -and $item.pv -and $item.pv -ne '0.0.0.0') { $webVersion = $item.pv; break }
}
Report ($null -ne $webVersion) 'WebView2 runtime' $(if ($webVersion) { $webVersion } else { 'unavailable' })
$libraryOk = $false
try {
    if ([string]::IsNullOrWhiteSpace($env:BENZI_LIBRARY)) { throw 'not set' }
    if (-not (Test-Path -LiteralPath $env:BENZI_LIBRARY -PathType Container)) { throw 'directory unavailable' }
    $null = Get-ChildItem -LiteralPath $env:BENZI_LIBRARY -Force -ErrorAction Stop | Select-Object -First 1
    $libraryOk = $true
    Report $true 'BENZI_LIBRARY' 'directory readable'
} catch { Report $false 'BENZI_LIBRARY' $_.Exception.Message }
try {
    if ([string]::IsNullOrWhiteSpace($env:BENZI_DATA_DIR)) { throw 'not set' }
    if (-not $libraryOk) { throw 'library must be readable before checking data directory' }
    $lib = [IO.Path]::GetFullPath($env:BENZI_LIBRARY).TrimEnd('\', '/') + '\'
    $data = [IO.Path]::GetFullPath($env:BENZI_DATA_DIR).TrimEnd('\', '/') + '\'
    if ($data.StartsWith($lib, [StringComparison]::OrdinalIgnoreCase)) { throw 'data directory must not be inside library' }
    if (-not (Test-Path -LiteralPath $env:BENZI_DATA_DIR -PathType Container)) { $null = New-Item -ItemType Directory -Path $env:BENZI_DATA_DIR -ErrorAction Stop }
    $probe = Join-Path $env:BENZI_DATA_DIR ([IO.Path]::GetRandomFileName())
    $stream = [IO.File]::Open($probe, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
    try { $stream.WriteByte(0) } finally { $stream.Dispose(); Remove-Item -LiteralPath $probe -Force -ErrorAction Stop }
    Report $true 'BENZI_DATA_DIR' 'directory writable'
    if ([IO.Path]::GetPathRoot($data) -ieq 'C:\') { Write-Warning 'BENZI_DATA_DIR is on C drive' }
    else { Write-Host "$([char]0x2714) BENZI_DATA_DIR is not on C drive" }
} catch { Report $false 'BENZI_DATA_DIR' $_.Exception.Message }
if ($failed) { Write-Host 'Environment check failed.'; exit 1 }
Write-Host 'Environment check passed.'
exit 0
