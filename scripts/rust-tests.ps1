# Run the Rust unit tests on Windows: .\scripts\rust-tests.ps1 [filter]
#
# Why this script: Tauri imports TaskDialogIndirect from comctl32.dll, which
# only exists in comctl32 version 6. The app binary carries a manifest asking
# for v6; the test binary does not, so plain `cargo test` dies at start with
# STATUS_ENTRYPOINT_NOT_FOUND (0xc0000139). A manifest file next to the test
# exe fixes it. Windows caches "no manifest" per file, so the exe's timestamp
# is bumped after the manifest is written.
#
# Builds into target/check with --no-default-features, the same as the dev app
# features, so it never fights `npm run tauri:dev` for the build lock.
param([string]$Filter = "", [Parameter(ValueFromRemainingArguments = $true)][string[]]$Rest = @())  # e.g. -- --ignored
# Windows PowerShell turns a native tool's stderr (cargo's "Updating crates.io
# index") into error records; under 'Stop', as GitHub Actions sets it, the
# first one kills the run. Exit codes are checked by hand below.
$ErrorActionPreference = 'Continue'
$root = Split-Path $PSScriptRoot
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) { $env:PATH += ";$env:USERPROFILE\.cargo\bin" }
$env:CARGO_TARGET_DIR = Join-Path $root "src-tauri\target\check"

Push-Location (Join-Path $root "src-tauri")
try {
    $out = cargo test --no-default-features --lib --no-run --message-format=json 2>$null
    if ($LASTEXITCODE -ne 0) { cargo test --no-default-features --lib --no-run; exit 1 }
} finally { Pop-Location }
$exe = $out | ForEach-Object { try { $_ | ConvertFrom-Json } catch {} } |
    Where-Object { $_.reason -eq "compiler-artifact" -and $_.executable } |
    Select-Object -ExpandProperty executable -Last 1
if (-not $exe) { throw "cargo did not report a test executable" }

@'
<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency><dependentAssembly>
    <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
  </dependentAssembly></dependency>
</assembly>
'@ | Set-Content -Encoding utf8 "$exe.manifest"
(Get-Item $exe).LastWriteTime = Get-Date

if ($Filter) {
    # A filter is a plain substring, not a pattern ("a|b" matches nothing), and
    # libtest reports "ok. 0 passed" for it, which reads as a pass. Refuse it.
    $matched = @(& $exe $Filter --list 2>$null | Where-Object { $_ -match ': test$' }).Count
    if ($matched -eq 0) { Write-Host "filter '$Filter' matched no tests (it is a substring, not a pattern)" -ForegroundColor Red; exit 2 }
    & $exe $Filter @Rest
} else { & $exe @Rest }
exit $LASTEXITCODE
