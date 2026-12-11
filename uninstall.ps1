$ErrorActionPreference = "Stop"
$BinDir = Join-Path $env:LOCALAPPDATA "ProTube\bin"
$Exe = Join-Path $BinDir "protube.exe"
if (Test-Path -LiteralPath $Exe) {
    $Item = Get-Item -LiteralPath $Exe -Force
    if ($Item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Inspect the executable reparse point before removing it." }
    Remove-Item -LiteralPath $Exe -Force
}
# Remove the dedicated directory and PATH entry only when no other files remain.
if ((Test-Path -LiteralPath $BinDir) -and @(Get-ChildItem -LiteralPath $BinDir -Force).Count -eq 0) {
    Remove-Item -LiteralPath $BinDir
}
if (-not (Test-Path -LiteralPath $BinDir)) {
    $UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
    $Clean = ($UserPath -split ";" | Where-Object { $_ -and $_.TrimEnd("\") -ine $BinDir.TrimEnd("\") }) -join ";"
    [Environment]::SetEnvironmentVariable("Path", $Clean, "User")
}
Write-Host "ProTube removed. Shared dependencies, settings, history, cookies and downloads are preserved."
