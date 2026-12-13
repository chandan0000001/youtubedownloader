param(
    [string]$Version = "latest",
    [switch]$Auto,
    [switch]$StartMenu,
    [switch]$FromSource
)
$ErrorActionPreference = "Stop"
if ($FromSource) { & (Join-Path $PSScriptRoot "build.ps1") -StartMenu:$StartMenu; exit $LASTEXITCODE }
Set-StrictMode -Version Latest
function Refresh-SessionPath {
    # Retain process-specific paths and add persistent package-manager updates.
    $Parts = @($env:Path -split ";") + @([Environment]::GetEnvironmentVariable("Path", "Machine") -split ";") + @([Environment]::GetEnvironmentVariable("Path", "User") -split ";")
    $env:Path = ($Parts | Where-Object { $_ } | Select-Object -Unique) -join ";"
}
function Get-HttpsFile([string]$Url, [string]$Path) {
    if (-not $Url.StartsWith("https://")) { throw "Only HTTPS release downloads are accepted." }
    Invoke-WebRequest -Uri $Url -OutFile $Path -UseBasicParsing
}
function Get-Requirements([string]$Binary) {
    $Raw = & $Binary --doctor --json
    if ($LASTEXITCODE -notin @(0, 1)) { throw "Dependency diagnostics failed." }
    $Status = @($Raw | ConvertFrom-Json)
    foreach ($Entry in $Status) {
        $Label = if ($Entry.ready) { "OK" } else { "MISSING / INCOMPATIBLE" }
        Write-Host "[$Label] $($Entry.name)  $($Entry.detail)"
    }
    return @($Status | Where-Object { -not $_.ready } | ForEach-Object { $_.name })
}
function Invoke-ProTubeInstall {
Write-Host "PROTUBE - Installation Assistant"
$Architecture = [Environment]::GetEnvironmentVariable("PROCESSOR_ARCHITEW6432")
if (-not $Architecture) { $Architecture = $env:PROCESSOR_ARCHITECTURE }
if ($env:OS -ne "Windows_NT" -or $Architecture -ne "AMD64") {
    throw "A Windows x86_64 release is required. Other architectures need a supported source build."
}
Write-Host "Operating system: $([Environment]::OSVersion.VersionString)"
Write-Host "Architecture: x86_64"
$Existing = Get-Command protube -ErrorAction SilentlyContinue
if ($Existing) { Write-Host "Existing installation: $($Existing.Source)" }
$TagPath = if ($Version -eq "latest") { "latest" } else { "tags/$Version" }
$Release = Invoke-RestMethod -Uri "https://api.github.com/repos/chandan0000001/youtubedownloader/releases/$TagPath"
if ($Release.draft -or $Release.prerelease) { throw "Refusing a draft or prerelease." }
$Stage = Join-Path ([IO.Path]::GetTempPath()) ("protube-install-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $Stage | Out-Null
$OwnerSid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$PrivateAcl = New-Object Security.AccessControl.DirectorySecurity
$PrivateAcl.SetSecurityDescriptorSddlForm("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;$OwnerSid)")
Set-Acl -LiteralPath $Stage -AclObject $PrivateAcl
$Pending = $null
$Backup = $null
try {
    $AssetName = "protube-windows-x86_64.exe"
    foreach ($Name in @($AssetName, "SHA256SUMS.txt", "release-manifest.json")) {
        $Assets = @($Release.assets | Where-Object { $_.name -ceq $Name })
        if ($Assets.Count -ne 1) { throw "Missing or duplicate release asset $Name" }
        Get-HttpsFile $Assets[0].browser_download_url (Join-Path $Stage $Name)
    }
    $Manifest = Get-Content -LiteralPath (Join-Path $Stage "release-manifest.json") -Raw | ConvertFrom-Json
    if ($Manifest.schema_version -ne 1 -or $Manifest.commit_sha -notmatch "^(?:[a-fA-F0-9]{40}|[a-fA-F0-9]{64})$") { throw "Invalid release manifest." }
    if ($Release.tag_name -ne "latest" -and $Release.tag_name -ne "v$($Manifest.version)") { throw "Manifest/tag mismatch." }
    if ($Version -ne "latest" -and $Version -ne $Release.tag_name) { throw "Requested release mismatch." }
    $Binary = Join-Path $Stage $AssetName
    $Hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $Binary).Hash.ToLowerInvariant()
    $Info = $Manifest.assets.$AssetName
    $ChecksumLines = @(Get-Content -LiteralPath (Join-Path $Stage "SHA256SUMS.txt") | Where-Object { $_ -match "^[a-fA-F0-9]{64}\s+\*?protube-windows-x86_64\.exe$" })
    if ($ChecksumLines.Count -ne 1 -or $ChecksumLines[0].Split(" ", [StringSplitOptions]::RemoveEmptyEntries)[0].ToLowerInvariant() -ne $Hash -or $Info.sha256 -ne $Hash -or $Info.size_bytes -ne (Get-Item -LiteralPath $Binary).Length) {
        throw "Release checksum, size or manifest mismatch."
    }
    $Build = & $Binary --build-info
    if ($LASTEXITCODE -ne 0 -or ($Build -join " ") -notlike "*v$($Manifest.version)*" -or ($Build -join " ") -notlike "*$($Manifest.commit_sha.Substring(0,12))*") { throw "Executable identity mismatch." }
    $LifecycleHelp = (& $Binary --help | Out-String)
    if ($LifecycleHelp -match "--install-info") {
        $InstallArgs = @("--install", "--install-method", "power_shell_script")
        if ($Auto) { $InstallArgs += "--auto" }
        if ($StartMenu) { $InstallArgs += "--start-menu" }
        & $Binary @InstallArgs
        if ($LASTEXITCODE -ne 0) { throw "Native lifecycle installation failed. Previous installation is preserved." }
        return
    }
    $InitialMissing = @(Get-Requirements $Binary)
    if ($InitialMissing.Count -gt 0) {
        $HelpOut = (& $Binary --help | Out-String)
        if ($HelpOut -match "--setup") {
            if ($Auto) {
                & $Binary setup --auto
            } else {
                & $Binary setup
            }
            if ($LASTEXITCODE -ne 0) {
                throw "Dependency setup did not complete or requirements remain missing."
            }
        } else {
            while ($true) {
                $Missing = @(Get-Requirements $Binary)
                if ($Missing.Count -eq 0) { break }
                $Packages = @($Missing | ForEach-Object {
                    switch ($_) {
                        "yt-dlp" { "yt-dlp.yt-dlp" }
                        "yt-dlp-ejs" { "yt-dlp.yt-dlp" }
                        "ffmpeg" { "Gyan.FFmpeg" }
                        "ffprobe" { "Gyan.FFmpeg" }
                        "deno" { "DenoLand.Deno" }
                        "gallery-dl" { "mikf.gallery-dl" }
                        default { throw "Unknown dependency $_" }
                    }
                } | Select-Object -Unique)
                Write-Host "Required packages: $($Packages -join ', ')"
                foreach ($Package in $Packages) { Write-Host "winget install --id $Package --exact" }
                Write-Host "EJS guide: https://github.com/yt-dlp/yt-dlp/wiki/EJS"
                $Choice = if ($Auto) { "1" } else { Read-Host "[1] Auto Setup  [2] Manual Setup / recheck  [q] Cancel" }
                if ($Choice -eq "q") { throw "Installation cancelled." }
                if ($Choice -eq "1") {
                    if (-not (Get-Command winget -ErrorAction SilentlyContinue)) { throw "WinGet unavailable. Use Manual Setup." }
                    foreach ($Package in $Packages) {
                        & winget install --id $Package --exact --accept-source-agreements --accept-package-agreements
                        if ($LASTEXITCODE -ne 0) { throw "Package installation failed or elevation was declined." }
                    }
                    Refresh-SessionPath
                    if ($Auto -and @(Get-Requirements $Binary).Count -gt 0) { throw "Requirements remain unavailable. Use Manual Setup." }
                } elseif ($Choice -eq "2") {
                    Read-Host "Install the displayed requirements, then press Enter to recheck" | Out-Null
                    Refresh-SessionPath
                } else { throw "Invalid setup choice." }
            }
        }
    }
    $BinDir = Join-Path $env:LOCALAPPDATA "ProTube\bin"
    New-Item -ItemType Directory -Force -Path $BinDir | Out-Null
    if ((Get-Item -LiteralPath $BinDir -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Refusing installation into a reparse point." }
    $Target = Join-Path $BinDir "protube.exe"
    $Pending = Join-Path $BinDir (".protube-install-" + [Guid]::NewGuid().ToString("N") + ".tmp")
    Copy-Item -LiteralPath $Binary -Destination $Pending
    if (Test-Path -LiteralPath $Target) {
        if ((Get-Item -LiteralPath $Target -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Refusing an executable reparse point." }
        $Backup = Join-Path $BinDir (".protube-backup-" + [Guid]::NewGuid().ToString("N") + ".old")
        Move-Item -LiteralPath $Target -Destination $Backup
    }
    try { Move-Item -LiteralPath $Pending -Destination $Target }
    catch {
        if ($Backup) { Move-Item -LiteralPath $Backup -Destination $Target }
        throw
    }
    $UserPath = [string][Environment]::GetEnvironmentVariable("Path", "User")
    if (-not @($UserPath -split ";" | Where-Object { $_.TrimEnd("\") -ieq $BinDir.TrimEnd("\") }).Count) {
        [Environment]::SetEnvironmentVariable("Path", (($UserPath.TrimEnd(";") + ";" + $BinDir).TrimStart(";")), "User")
    }
    Refresh-SessionPath
    if ($Backup) {
        try { Remove-Item -LiteralPath $Backup -Force }
        catch { Write-Host "An active process holds the previous binary at $Backup. Close ProTube before removing this backup." }
    }
    Write-Host "Installed ProTube $($Manifest.version) at $Target"
} finally {
    if ($Pending -and (Test-Path -LiteralPath $Pending)) { Remove-Item -LiteralPath $Pending -Force }
    Remove-Item -LiteralPath $Stage -Recurse -Force
}

}
if ($MyInvocation.InvocationName -ne ".") { Invoke-ProTubeInstall }
