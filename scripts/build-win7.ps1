<#
.SYNOPSIS
    Builds the unified Windows 7 SP1 through Windows 11 x64 binary (`ConquestLauncher-<version>.exe`)
    and enforces zero Win8+/10+/UCRT imports via `scripts/verify_win7_pe.py`.

.DESCRIPTION
    - Leaves `src-tauri/Cargo.toml` and `src-tauri/Cargo.lock` completely untouched.
    - Downloads and SHA-256-verifies YY-Thunks v1.2.3 (`YY_Thunks_for_Win7.obj`, x64)
      to eliminate `ADVAPI32.dll!EventSetInformation` from `WebView2LoaderStatic.lib`.
    - Stages minimal Win7 patches (`windows-link` `combase.dll` -> `ole32.dll` across all
      locked versions, `windows-result 0.1.x` `windows_slim_errors` guard, and
      `static_vcruntime 3.x` static `libucrt.lib`) in `src-tauri/target/win7-patches/`.
    - Compiles with Rust nightly `-Z build-std=std,panic_abort --target x86_64-win7-windows-msvc`,
      `--cfg=windows_slim_errors`, and `-C target-feature=+crt-static`.
    - Verifies the resulting PE Import & Delay-Import tables with `scripts/verify_win7_pe.py`.
#>
[CmdletBinding()]
param(
    [string]$OutDir = "dist-artifacts",
    [string]$NightlyToolchain = "nightly",
    [string]$OutputFileName = "",
    [switch]$SkipSmokeTest
)

$ErrorActionPreference = "Stop"

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$TauriDir = Join-Path $RepoRoot "src-tauri"
$CacheDir = Join-Path $TauriDir "target\win7-cache"
$PatchDir = Join-Path $TauriDir "target\win7-patches"

$YyThunksVersion = "v1.2.3"
$YyThunksUrl = "https://github.com/Chuyu-Team/YY-Thunks/releases/download/$YyThunksVersion/YY-Thunks-Objs.zip"
$YyThunksSha256 = "4dc68ec8784e0afed7284e4393aec672873608161c3a5ae52faf618875d95b81"

$PkgJson = Get-Content (Join-Path $RepoRoot "package.json") -Raw | ConvertFrom-Json
$Version = $PkgJson.version
if (-not $Version) {
    throw "Could not read version from package.json"
}

Write-Host "=== Conquest Launcher $Version — Windows 7 SP1 x64 Legacy Build ===" -ForegroundColor Cyan

# 1. Verify Rust nightly + rust-src component
$nightlyCheck = & rustup run $NightlyToolchain rustc --version 2>&1
if ($LASTEXITCODE -ne 0) {
    throw "Rust toolchain '$NightlyToolchain' not available. Install via: rustup toolchain install $NightlyToolchain --component rust-src`n$nightlyCheck"
}
Write-Host "Using toolchain: $nightlyCheck"

$sysroot = (& rustup run $NightlyToolchain rustc --print sysroot).Trim()
$rustSrcPath = Join-Path $sysroot "lib\rustlib\src\rust\library\std"
if (-not (Test-Path $rustSrcPath)) {
    throw "Missing rust-src component for '$NightlyToolchain'. Install via: rustup component add rust-src --toolchain $NightlyToolchain"
}

# 2. Locate Python 3
$PythonCmd = $null
foreach ($cand in @("python", "python3", "py")) {
    if (Get-Command $cand -ErrorAction SilentlyContinue) {
        $PythonCmd = $cand
        break
    }
}
if (-not $PythonCmd) {
    throw "Python 3 is required to stage Win7 patches and verify PE imports."
}

# 3. Download & SHA-256 verify YY-Thunks v1.2.3
New-Item -ItemType Directory -Force -Path $CacheDir | Out-Null
$YyZip = Join-Path $CacheDir "YY-Thunks-Objs-$YyThunksVersion.zip"
$YyExtractDir = Join-Path $CacheDir "YY-Thunks-Objs-$YyThunksVersion"

if (-not (Test-Path $YyZip)) {
    Write-Host "Downloading YY-Thunks $YyThunksVersion from $YyThunksUrl ..."
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    Invoke-WebRequest -Uri $YyThunksUrl -OutFile $YyZip -UseBasicParsing
}

$actualHash = (Get-FileHash -Path $YyZip -Algorithm SHA256).Hash.ToLowerInvariant()
if ($actualHash -ne $YyThunksSha256) {
    Remove-Item -Force $YyZip -ErrorAction SilentlyContinue
    throw "YY-Thunks SHA-256 mismatch! Expected $YyThunksSha256, got $actualHash"
}
Write-Host "Verified YY-Thunks $YyThunksVersion SHA-256: $actualHash"

$YyObj = Get-ChildItem -Path $YyExtractDir -Recurse -Filter "YY_Thunks_for_Win7.obj" -ErrorAction SilentlyContinue |
    Where-Object { $_.FullName -match "[\\/]x64[\\/]" } |
    Select-Object -First 1

if (-not $YyObj) {
    if (Test-Path $YyExtractDir) {
        Remove-Item -Recurse -Force $YyExtractDir
    }
    Expand-Archive -Path $YyZip -DestinationPath $YyExtractDir -Force
    $YyObj = Get-ChildItem -Path $YyExtractDir -Recurse -Filter "YY_Thunks_for_Win7.obj" |
        Where-Object { $_.FullName -match "[\\/]x64[\\/]" } |
        Select-Object -First 1
}

if (-not $YyObj) {
    throw "Could not find x64 YY_Thunks_for_Win7.obj inside $YyExtractDir"
}
Write-Host "Using YY-Thunks object: $($YyObj.FullName)"

# 4. Ensure Windows Cargo registry sources are fetched (locked) and stage Win7 patches
Push-Location $TauriDir
$LockPath = Join-Path $TauriDir "Cargo.lock"
$LockBackup = Join-Path $PatchDir "Cargo.lock.orig"
$lockBackedUp = $false
try {
    & cargo fetch --locked --target x86_64-pc-windows-msvc
    if ($LASTEXITCODE -ne 0) {
        throw "cargo fetch --locked failed"
    }

    & $PythonCmd (Join-Path $TauriDir "win7-patches\prepare_win7_patches.py") `
        --manifest-dir $TauriDir `
        --yy-thunks-obj $YyObj.FullName `
        --out-dir $PatchDir
    if ($LASTEXITCODE -ne 0) {
        throw "prepare_win7_patches.py failed"
    }

    $CfgFile = Join-Path $PatchDir "cargo-win7.toml"
    Copy-Item -Force $LockPath $LockBackup
    $lockBackedUp = $true

    # 5. Build Win7 release binary (leaving host build.rs/proc-macros untouched by target rustflags)
    Write-Host "Building Conquest Launcher $Version for x86_64-win7-windows-msvc..." -ForegroundColor Cyan
    & rustup run $NightlyToolchain cargo build `
        --release `
        --bin conquest-launcher `
        --features tauri/custom-protocol `
        --target x86_64-win7-windows-msvc `
        -Z build-std=std,panic_abort `
        --config $CfgFile
    if ($LASTEXITCODE -ne 0) {
        throw "Win7 cargo build failed with exit code $LASTEXITCODE"
    }
} finally {
    if ($lockBackedUp -and (Test-Path $LockBackup)) {
        Copy-Item -Force $LockBackup $LockPath
        Remove-Item -Force $LockBackup -ErrorAction SilentlyContinue
    }
    Pop-Location
}

# 6. Hard PE Import Verification Gate (before copying into OutDir)
$BuiltExe = Join-Path $TauriDir "target\x86_64-win7-windows-msvc\release\conquest-launcher.exe"
if (-not (Test-Path $BuiltExe)) {
    throw "Expected Win7 binary not found at $BuiltExe"
}

Write-Host "Running PE Import Verifier..." -ForegroundColor Cyan
& $PythonCmd (Join-Path $RepoRoot "scripts\verify_win7_pe.py") $BuiltExe --verbose
if ($LASTEXITCODE -ne 0) {
    throw "PE Import Verifier FAILED for $BuiltExe!"
}

# 7. Copy verified versioned artifact
$OutPath = if ([System.IO.Path]::IsPathRooted($OutDir)) { $OutDir } else { Join-Path $RepoRoot $OutDir }
New-Item -ItemType Directory -Force -Path $OutPath | Out-Null
$OutName = if ($OutputFileName.Trim()) { $OutputFileName.Trim() } else { "ConquestLauncher-$Version.exe" }
$DestExe = Join-Path $OutPath $OutName
Copy-Item -Force $BuiltExe $DestExe

$SizeMb = [math]::Round((Get-Item $DestExe).Length / 1MB, 2)
Write-Host "Emitted artifact: $DestExe ($SizeMb MiB)" -ForegroundColor Green

# 8. Optional brief smoke launch (verify executable starts cleanly without loader/init crash)
if (-not $SkipSmokeTest) {
    Write-Host "Running brief process smoke launch..." -ForegroundColor Cyan
    $proc = Start-Process -FilePath $DestExe -PassThru
    try {
        Start-Sleep -Seconds 3
        $proc.Refresh()
        if ($proc.HasExited) {
            throw "Smoke launch failed: process exited prematurely with code $($proc.ExitCode)"
        }
        Write-Host "Smoke launch PASSED (PID $($proc.Id) alive cleanly after 3s)." -ForegroundColor Green
    } finally {
        if (-not $proc.HasExited) {
            Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
        }
    }
}

Write-Host "=== Windows 7 SP1 x64 Legacy build & verification SUCCEEDED ===" -ForegroundColor Green
