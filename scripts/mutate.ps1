# Mutation check: prove a Rust test can fail. Puts the old (or a broken) code back
# for one run of the test, then restores the file byte for byte, even on a crash.
#   .\scripts\mutate.ps1 -File src-tauri\src\gector.rs -Find "cache.get(sensitivity," -Replace "cache.get(`"`"," -Test sensitivity_misses
#
# -Find is plain text and must occur exactly once (add -All to replace every
# occurrence). -Test is the rust-tests.ps1 filter (a substring).
# Exit 0 = RED: the test caught the mutation (good).
# Exit 1 = GREEN: the mutation survived, so the test misses the bug.
# Exit 2 = the check could not run (text not found, filter matched nothing, build error).
# The dev app rebuilds on each file change; run wait-dev-app.ps1 afterwards.
param(
    [Parameter(Mandatory)][string]$File,
    [Parameter(Mandatory)][string]$Find,
    [Parameter(Mandatory)][AllowEmptyString()][string]$Replace,
    [Parameter(Mandatory)][string]$Test,
    [switch]$All
)
$root = Split-Path $PSScriptRoot
$path = if ([IO.Path]::IsPathRooted($File)) { $File } else { Join-Path $root $File }
$orig = [IO.File]::ReadAllBytes($path)
$utf8 = New-Object System.Text.UTF8Encoding($false)
$text = $utf8.GetString($orig)
# A multi-line -Find typed with plain newlines still matches a CRLF file.
if ($text.Contains("`r`n") -and -not $Find.Contains("`r`n")) {
    $Find = $Find.Replace("`n", "`r`n"); $Replace = $Replace.Replace("`n", "`r`n")
}
$count = ([regex]::Matches($text, [regex]::Escape($Find))).Count
if ($count -eq 0) { Write-Host "mutate: -Find text not in $File" -ForegroundColor Red; exit 2 }
if ($count -gt 1 -and -not $All) { Write-Host "mutate: -Find text occurs $count times in $File (use -All, or a longer -Find)" -ForegroundColor Red; exit 2 }

$code = -1
try {
    [IO.File]::WriteAllBytes($path, $utf8.GetBytes($text.Replace($Find, $Replace)))
    & (Join-Path $PSScriptRoot "rust-tests.ps1") $Test 2>&1 |
        Where-Object { "$_" -match '^test |test result|panicked|^error|matched no tests' } | ForEach-Object { "  $_" }
    $code = $LASTEXITCODE
} finally {
    [IO.File]::WriteAllBytes($path, $orig)
    $back = [IO.File]::ReadAllBytes($path)
    if (-not [System.Linq.Enumerable]::SequenceEqual([byte[]]$back, [byte[]]$orig)) {
        Write-Host "mutate: RESTORE FAILED for $File - fix it by hand (git diff)" -ForegroundColor Red; exit 3
    }
}
# libtest exits 101 on a failed test; rust-tests.ps1 exits 1 on a build error, 2 on a bad filter.
if ($code -eq 101) { "RED: the test caught the mutation; $File restored"; exit 0 }
if ($code -eq 0) { "GREEN: the mutation survived, the test does not catch it; $File restored"; exit 1 }
"mutate: could not run the test (exit ${code}: build error or bad filter, see above); $File restored"
exit 2
