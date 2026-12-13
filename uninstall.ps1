param([switch]$DryRun,[switch]$Purge)
$ErrorActionPreference = "Stop"
$BinDir = Join-Path $env:LOCALAPPDATA "ProTube\bin"
$Exe = Join-Path $BinDir "protube.exe"
$Ancestor = $Exe
while ($Ancestor) {
    if (Test-Path -LiteralPath $Ancestor) {
        if ((Get-Item -LiteralPath $Ancestor -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Refusing a reparse-point uninstall path." }
    }
    $Ancestor = Split-Path -Parent $Ancestor
}
if (-not (Test-Path -LiteralPath $Exe)) {
    Write-Host "ProTube is already absent. Shared dependencies and user data are preserved."
    exit 0
}
$Identity = (& $Exe --build-info | Out-String)
if ($LASTEXITCODE -ne 0 -or -not $Identity.StartsWith("ProTube v") -or $Identity -notlike "*https://github.com/chandan0000001/youtubedownloader*") { throw "Cannot verify ProTube ownership. Inspect this one file manually: $Exe" }
$HelpText = (& $Exe --help | Out-String)
$SupportsLifecycle = $HelpText -match "--uninstall"
if ($SupportsLifecycle) {
    $Arguments = @("--uninstall")
    if ($DryRun) { $Arguments += "--dry-run" }
    if ($Purge) { $Arguments += "--purge" }
    & $Exe @Arguments
    if ($LASTEXITCODE -ne 0) { throw "Native uninstallation failed; inspect the displayed scope and error." }
    return
}
Write-Host "Legacy removal target: $Exe"
Write-Host "Preserve all shared dependencies, settings, history, cookies, source checkouts and downloaded media."
if ($DryRun) { return }
if ($Purge) { throw "Legacy purge is unavailable. Upgrade before using native --uninstall --purge." }
if ((Read-Host "Remove only this executable? [y/N]") -notmatch "^(?i:y|yes)$") { Write-Host "Cancelled."; return }
Remove-Item -LiteralPath $Exe -Force
if (Test-Path -LiteralPath $Exe) { throw "Executable is still locked. Close ProTube and retry." }
# Keep the existing dedicated directory/PATH when unrelated contents remain.
if (@(Get-ChildItem -LiteralPath $BinDir -Force).Count -eq 0) {
    Remove-Item -LiteralPath $BinDir
    $UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
    $Clean = ($UserPath -split ";" | Where-Object { $_ -and $_.TrimEnd("\") -ine $BinDir.TrimEnd("\") }) -join ";"
    [Environment]::SetEnvironmentVariable("Path", $Clean, "User")
}
Write-Host "ProTube removed. Shared dependencies and all user data are preserved."
