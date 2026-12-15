param(
    [string]$OutDir = "$PSScriptRoot\..\target\print-matrix",
    [switch]$Open
)

# Native commands write progress to stderr; keep Continue and check $LASTEXITCODE explicitly.
$ErrorActionPreference = 'Continue'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
Set-Location $root

$diag = Join-Path $root 'target\release\oxide-diag.exe'
if (-not (Test-Path -LiteralPath $diag)) {
    Write-Host 'Building release diagnostics binary...'
    cargo build --release
}
if (-not (Test-Path -LiteralPath $diag)) {
    throw "Missing $diag. Run 'cargo build --release' first."
}

New-Item -ItemType Directory -Path $OutDir -Force | Out-Null

& $diag print-diagnostics --out (Join-Path $OutDir 'print-diagnostics.txt')
if ($LASTEXITCODE -ne 0) { throw 'print-diagnostics failed' }

& $diag print-sample --output (Join-Path $OutDir 'print-test-a4-300.pdf') --dpi 300
if ($LASTEXITCODE -ne 0) { throw 'print-sample 300 DPI failed' }
& $diag print-sample --output (Join-Path $OutDir 'print-test-a4-600.pdf') --dpi 600
if ($LASTEXITCODE -ne 0) { throw 'print-sample 600 DPI failed' }

Write-Host ""
Write-Host "Generated print-test PDFs and diagnostics in: $OutDir"
Write-Host "Follow docs/PRINT_TEST_MATRIX.md, print the PDFs (and test the app's Print path), then fill in the sign-off table."
if ($Open) { Start-Process explorer.exe $OutDir }
