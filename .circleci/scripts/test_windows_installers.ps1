param([Parameter(Mandatory=$true)][string]$Candidate)
$ErrorActionPreference = "Stop"
$Root = (Resolve-Path (Join-Path $PSScriptRoot "../..")).Path
$Candidate = (Resolve-Path $Candidate).Path
$Scratch = Join-Path ([IO.Path]::GetTempPath()) ("protube-installer-test-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $Scratch | Out-Null
$OriginalLocal = $env:LOCALAPPDATA
$OriginalPath = $env:Path
try {
    $env:LOCALAPPDATA = $Scratch
    . (Join-Path $Root "install.ps1") -Version v0.1.6 -Auto
    $Hash = (Get-FileHash $Candidate -Algorithm SHA256).Hash.ToLowerInvariant()
    $Size = (Get-Item $Candidate).Length
    $Commit = (& git -C $Root rev-parse HEAD).Trim()
    $script:Manifest = @{schema_version=1; version="0.1.6"; commit_sha=$Commit; assets=@{"protube-windows-x86_64.exe"=@{sha256=$Hash;size_bytes=$Size}}}
    function Invoke-RestMethod { return @{tag_name="v0.1.6";draft=$false;prerelease=$false;assets=@(
        @{name="protube-windows-x86_64.exe";browser_download_url="https://fixture/binary"},
        @{name="SHA256SUMS.txt";browser_download_url="https://fixture/sums"},
        @{name="release-manifest.json";browser_download_url="https://fixture/manifest"}
    )} }
    function Get-HttpsFile([string]$Url,[string]$Path) {
        if ($Url.EndsWith("/binary")) { Copy-Item $Candidate $Path }
        elseif ($Url.EndsWith("/sums")) { Set-Content $Path "$Hash  protube-windows-x86_64.exe" -Encoding ASCII }
        else { $script:Manifest | ConvertTo-Json -Depth 5 | Set-Content $Path -Encoding UTF8 }
    }
    function Get-Requirements { return @() }
    # Mock persistent PATH writes while preserving installation filesystem behavior.
    function Refresh-SessionPath {}
    $Body = (Get-Command Invoke-ProTubeInstall).ScriptBlock.ToString()
    $Body = $Body.Replace('[Environment]::GetEnvironmentVariable("Path", "User")', '(Read-FixturePath)')
    $Body = $Body.Replace('[Environment]::SetEnvironmentVariable("Path", (($UserPath.TrimEnd(";") + ";" + $BinDir).TrimStart(";")), "User")', '$script:FixturePath = $BinDir')
    function Read-FixturePath { return "" }
    $script:FixturePath = ""
    $Install = [ScriptBlock]::Create($Body)
    & $Install
    & $Install
    $Target = Join-Path $Scratch "ProTube/bin/protube.exe"
    if ((Get-FileHash $Target -Algorithm SHA256).Hash.ToLowerInvariant() -ne $Hash) { throw "Repeated install mismatch" }
    $script:Manifest.assets."protube-windows-x86_64.exe".sha256 = "0" * 64
    $Rejected = $false
    try { & $Install } catch { $Rejected = $true }
    if (-not $Rejected -or (Get-FileHash $Target -Algorithm SHA256).Hash.ToLowerInvariant() -ne $Hash) { throw "Failed upgrade did not preserve executable" }

    $Shared = Join-Path $Scratch "shared"
    New-Item -ItemType Directory -Path $Shared | Out-Null
    foreach ($Name in @("yt-dlp","ffmpeg","ffprobe","deno","gallery-dl","python","cargo","rustc","node","npm","git","cmake","vs-build-tools")) {
        Set-Content (Join-Path $Shared $Name) "preserve"
    }
    Set-Content (Join-Path $Scratch "history.fixture") "preserve"
    $Uninstall = Get-Content (Join-Path $Root "uninstall.ps1") -Raw
    $Uninstall = $Uninstall.Replace('[Environment]::GetEnvironmentVariable("Path", "User")', '(Read-FixturePath)')
    $Uninstall = $Uninstall.Replace('[Environment]::SetEnvironmentVariable("Path", $Clean, "User")', '$script:FixturePath = $Clean')
    & ([ScriptBlock]::Create($Uninstall))
    & ([ScriptBlock]::Create($Uninstall))
    if (Test-Path $Target) { throw "Uninstall retained executable" }
    if (@(Get-ChildItem $Shared).Count -ne 13 -or -not (Test-Path (Join-Path $Scratch "history.fixture"))) { throw "Shared dependency or data was removed" }
    Write-Host "Native Windows fixture install, repeat, invalid checksum, failed upgrade and uninstall preservation passed."
} finally {
    $env:LOCALAPPDATA = $OriginalLocal
    $env:Path = $OriginalPath
    Remove-Item -LiteralPath $Scratch -Recurse -Force
}
