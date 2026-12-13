# Dot-source in EACH PowerShell step that invokes Rust. Step-local PATH changes
# from provisioning/build steps do not carry into subsequent CircleCI processes.
$ErrorActionPreference = "Stop"

function Assert-ProTubeWindowsRust {
    if ($env:RUSTUP_TOOLCHAIN -ne "stable-x86_64-pc-windows-msvc") {
        throw "Expected the configured Windows MSVC toolchain; refusing a different Rust host."
    }
    foreach ($Tool in @("cargo", "rustc", "rustup")) {
        $Expected = Join-Path (Join-Path $env:CARGO_HOME "bin") "$Tool.exe"
        $Selected = Get-Command $Tool -ErrorAction Stop
        if ($Selected.CommandType -ne "Application" -or [IO.Path]::GetFullPath($Selected.Source) -ine [IO.Path]::GetFullPath($Expected)) {
            throw "Unexpected $Tool command. Expected $Expected; selected $($Selected.Source)."
        }
    }
    $ExpectedRustc = Join-Path (Join-Path $env:CARGO_HOME "bin") "rustc.exe"
    if ($env:RUSTC -and [IO.Path]::GetFullPath($env:RUSTC) -ine [IO.Path]::GetFullPath($ExpectedRustc)) {
        throw "Cargo's RUSTC overrides the configured compiler shim."
    }
    if ($env:CARGO_BUILD_TARGET -and $env:CARGO_BUILD_TARGET -ne "x86_64-pc-windows-msvc") {
        throw "CARGO_BUILD_TARGET conflicts with the verified MSVC release target."
    }
    $Details = (& $ExpectedRustc -vV | Out-String)
    if ($LASTEXITCODE -ne 0 -or $Details -notmatch '(?m)^host: x86_64-pc-windows-msvc\s*$') {
        throw "Configured rustc did not report the required x86_64-pc-windows-msvc host."
    }
    Write-Host "Verified Rust context: $($env:RUSTUP_TOOLCHAIN); cargo=$(Join-Path (Join-Path $env:CARGO_HOME 'bin') 'cargo.exe')"
}

function Use-ProTubeWindowsRust {
    if ($env:OS -ne "Windows_NT" -or -not $env:CARGO_HOME -or -not $env:RUSTUP_HOME) {
        throw "Windows CI must define CARGO_HOME and RUSTUP_HOME before selecting Rust."
    }
    $RustBin = Join-Path $env:CARGO_HOME "bin"
    foreach ($Tool in @("cargo", "rustc", "rustup")) {
        if (-not (Test-Path -LiteralPath (Join-Path $RustBin "$Tool.exe") -PathType Leaf)) {
            throw "Missing configured Rust tool: $RustBin\$Tool.exe. Run Windows toolchain provisioning first."
        }
    }
    $Parts = @($RustBin, "C:\Program Files\NASM", "C:\Program Files\CMake\bin", "C:\Program Files\nodejs") + @($env:Path -split ";") + @([Environment]::GetEnvironmentVariable("Path", "Machine") -split ";") + @([Environment]::GetEnvironmentVariable("Path", "User") -split ";")
    $env:Path = ($Parts | Where-Object { $_ } | Select-Object -Unique) -join ";"
    $env:RUSTUP_TOOLCHAIN = "stable-x86_64-pc-windows-msvc"
    Assert-ProTubeWindowsRust
}

Use-ProTubeWindowsRust
