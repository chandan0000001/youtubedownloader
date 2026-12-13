param([Parameter(Mandatory=$true)][string]$Candidate)
$ErrorActionPreference = "Stop"
$Candidate = (Resolve-Path -LiteralPath $Candidate).Path
$Context = Join-Path $PSScriptRoot "windows_rust_context.ps1"
. $Context
$OriginalPath = $env:Path
$OriginalToolchain = $env:RUSTUP_TOOLCHAIN
$Scratch = Join-Path ([IO.Path]::GetTempPath()) ("protube-rust-context-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $Scratch | Out-Null
try {
    $Shadow = Join-Path $Scratch "shadow"
    New-Item -ItemType Directory -Path $Shadow | Out-Null
    [IO.File]::WriteAllText((Join-Path $Shadow "cargo.cmd"), "@echo off`r`nexit /b 73`r`n", [Text.Encoding]::ASCII)
    $env:Path = "$Shadow;$OriginalPath"
    $Rejected = $false
    try { Assert-ProTubeWindowsRust } catch { $Rejected = $true }
    if (-not $Rejected) { throw "A PATH-shadowed cargo command was not rejected." }
    $env:Path = $OriginalPath
    $env:RUSTUP_TOOLCHAIN = "stable-x86_64-pc-windows-gnu"
    $Rejected = $false
    try { Assert-ProTubeWindowsRust } catch { $Rejected = $true }
    if (-not $Rejected) { throw "A GNU host selector was not rejected before compilation." }

    # Restore a real native context, then exercise the exact fixture-to-Cargo boundary.
    . $Context
    & (Join-Path $PSScriptRoot "test_windows_installers.ps1") -Candidate $Candidate
    Assert-ProTubeWindowsRust

    $Source = Join-Path $Scratch "src"
    New-Item -ItemType Directory -Path $Source | Out-Null
    $Manifest = Join-Path $Scratch "Cargo.toml"
    [IO.File]::WriteAllText($Manifest, "[package]`nname = `"protube_msvc_context_probe`"`nversion = `"0.0.0`"`nedition = `"2021`"`n[workspace]`n", [Text.UTF8Encoding]::new($false))
    [IO.File]::WriteAllText((Join-Path $Source "lib.rs"), '#[test] fn release_test_uses_native_msvc() { assert!(cfg!(all(windows, target_arch = "x86_64", target_env = "msvc"))); }', [Text.UTF8Encoding]::new($false))
    $Output = Join-Path $Scratch "cargo-output.log"
    $Errors = Join-Path $Scratch "cargo-errors.log"
    $Cargo = Join-Path (Join-Path $env:CARGO_HOME "bin") "cargo.exe"
    $Arguments = @("test", "--release", "--offline", "--manifest-path", ('"' + $Manifest + '"'), "--target-dir", ('"' + (Join-Path $Scratch "target") + '"'))
    $Probe = Start-Process -FilePath $Cargo -ArgumentList $Arguments -WorkingDirectory $Scratch -NoNewWindow -PassThru -RedirectStandardOutput $Output -RedirectStandardError $Errors
    try {
        [void]$Probe.Handle
        if (-not $Probe.WaitForExit(120000)) {
            Write-Host "MSVC probe exceeded 120 seconds; owned cargo PID=$($Probe.Id)."
            $Probe.Kill()
            [void]$Probe.WaitForExit(5000)
            throw "Bounded native release-test probe timed out."
        }
        # Refresh ensures Windows PowerShell observes the completed process exit code.
        $Probe.Refresh()
        Get-Content -LiteralPath $Output
        Get-Content -LiteralPath $Errors
        if ($Probe.ExitCode -ne 0) { throw "Post-fixture native MSVC release test failed: $($Probe.ExitCode)" }
    } finally {
        $Probe.Dispose()
    }
    Write-Host "Native Rust context regressions passed: PATH shadow, GNU selector, installer restoration and actual MSVC release compilation/link/test."
} finally {
    $env:Path = $OriginalPath
    $env:RUSTUP_TOOLCHAIN = $OriginalToolchain
    Remove-Item -LiteralPath $Scratch -Recurse -Force
}
