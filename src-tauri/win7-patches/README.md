# Windows 7 SP1 x64 Legacy Build Patches

This directory contains the minimal, Win7-only Cargo patch generator used exclusively by
`scripts/build-win7.ps1` and the Windows 7 CI job. The default `src-tauri/Cargo.toml` and
`src-tauri/Cargo.lock` for Windows 10/11, macOS, and Linux builds are never modified.

## Why these patches exist

1. **`windows-link` (`0.2.x` & `0.101.x`, `combase.dll` -> `ole32.dll`)**:
   - `windows-core 0.62.x`, `windows 0.62.x`, and `windows-sys 0.61.x` / `0.101.x` all
     bind `CoTaskMemAlloc`, `CoTaskMemFree`, and `CoCreateFreeThreadedMarshaler` directly
     to `combase.dll` via `windows_link::link!` (`raw-dylib`).
   - `combase.dll` was introduced in Windows 8 and does not exist on Windows 7 SP1.
   - All three functions live in `ole32.dll` on Windows 7 SP1 (and remain exported by
     `ole32.dll` on Windows 8/10/11 via API forwarders).
   - Redirecting those three symbols inside the `windows-link::link!` macro covers all
     `windows-rs` crates uniformly without copying the large `windows`/`windows-sys` trees.
2. **`windows-result 0.1.x` (`windows_slim_errors` guard for `RoOriginateErrorW`)**:
   - `windows-result 0.4.1` natively honors `RUSTFLAGS="--cfg=windows_slim_errors"`,
     compiling out `api-ms-win-core-winrt-error-l1-1-0.dll!RoOriginateErrorW`.
   - `windows-result 0.1.2` (pulled transitively by `sysinfo 0.33.x`) predates that flag;
     this patch adds the identical `#[cfg(not(windows_slim_errors))]` guard so WinRT error
     origination can never be linked into the Windows 7 binary.
3. **`static_vcruntime 3.x` (static `libucrt.lib` on `target_vendor = "win7"`)**:
   - `tauri-build` invokes `static_vcruntime::metabuild()`, which passes
     `/NODEFAULTLIB:libucrt.lib` and `/DEFAULTLIB:ucrt.lib` (hybrid CRT) even when
     `-C target-feature=+crt-static` is set.
   - Unpatched Windows 7 SP1 lacks the Universal CRT (`api-ms-win-crt-*.dll`, KB2999226).
     For `target_vendor = "win7"`, this patch switches back to `/NODEFAULTLIB:ucrt.lib`
     and `/DEFAULTLIB:libucrt.lib` so the executable is 100% self-contained.

## How it is applied

`scripts/build-win7.ps1` runs `prepare_win7_patches.py`, which stages the patched copies into
`src-tauri/target/win7-patches/` (gitignored), passes `--config src-tauri/target/win7-patches/cargo-win7.toml`
to Cargo, and restores `src-tauri/Cargo.lock` untouched on completion.
