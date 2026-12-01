# Wait until the running dev app (npm run tauri:dev) was built after your last edit.
#   .\scripts\wait-dev-app.ps1                  # newer than the newest Rust source or Cargo file
#   .\scripts\wait-dev-app.ps1 -Since path\to\file.rs -TimeoutSec 300
#
# tauri dev rebuilds and restarts silent-voice.exe on every Rust file change, so
# "fresh" = the process started after the newest edit. Exit 0 when fresh,
# 1 on timeout (then read the dev server output: a compile error stops the rebuild).
param([string]$Since = "", [int]$TimeoutSec = 300)
$root = Split-Path $PSScriptRoot
$edited = if ($Since) { (Get-Item $Since).LastWriteTime } else {
    Get-ChildItem (Join-Path $root "src-tauri\src") -Recurse -Filter *.rs |
        ForEach-Object { $_.LastWriteTime } |
        ForEach-Object -Begin { $max = (Get-Item (Join-Path $root "src-tauri\Cargo.toml")).LastWriteTime } -Process { if ($_ -gt $max) { $max = $_ } } -End { $max }
}
$deadline = (Get-Date).AddSeconds($TimeoutSec)
while ((Get-Date) -lt $deadline) {
    $p = Get-Process silent-voice -ErrorAction SilentlyContinue | Sort-Object StartTime -Descending | Select-Object -First 1
    if ($p -and $p.StartTime -gt $edited) {
        "dev app fresh: started {0:HH:mm:ss}, last edit {1:HH:mm:ss}" -f $p.StartTime, $edited
        exit 0
    }
    Start-Sleep -Seconds 2
}
$state = if ($p) { "running since {0:HH:mm:ss} (older than the edit)" -f $p.StartTime } else { "not running" }
"timeout after ${TimeoutSec}s: dev app $state, last edit {0:HH:mm:ss}. Check the dev server output for a compile error." -f $edited
exit 1
