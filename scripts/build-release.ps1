param(
    [switch]$SkipChecks,
    [switch]$Installer
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
Set-Location $root

if (-not $SkipChecks) {
    cargo check --all-targets
    if ($LASTEXITCODE -ne 0) { throw 'cargo check failed' }
    cargo test
    if ($LASTEXITCODE -ne 0) { throw 'cargo test failed' }
    cargo clippy --all-targets -- -D warnings
    if ($LASTEXITCODE -ne 0) { throw 'cargo clippy failed' }
}

cargo build --release
if ($LASTEXITCODE -ne 0) { throw 'cargo build --release failed' }

# ort's cache may leave a zero-byte DirectML placeholder. It must never be shipped beside the
# executable: a real DirectML.dll comes from Windows (System32) or the DirectML redistributable.
Get-ChildItem (Join-Path $root 'target\release') -Recurse -Filter 'DirectML.dll' -File -ErrorAction SilentlyContinue |
    Where-Object { $_.Length -eq 0 } |
    ForEach-Object {
        Write-Host "Removing zero-byte placeholder: $($_.FullName)"
        Remove-Item -LiteralPath $_.FullName -Force
    }

$version = (Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
$release = Join-Path $root 'target\release'
$stage = Join-Path $release 'package'
if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
New-Item -ItemType Directory -Path $stage -Force | Out-Null

$files = @(
    'oxide-studio-publisher.exe',
    'oxide-diag.exe',
    'README.md',
    'CHANGELOG.md',
    'docs\PRINT_TEST_MATRIX.md'
)
foreach ($f in $files) {
    $src = Join-Path $root $f
    if (-not (Test-Path -LiteralPath $src)) { throw "Missing release input: $f" }
    Copy-Item -LiteralPath $src -Destination (Join-Path $stage (Split-Path $f -Leaf)) -Force
}

$zip = Join-Path $release "oxide-studio-publisher-$version-win64.zip"
if (Test-Path -LiteralPath $zip) { Remove-Item -LiteralPath $zip -Force }
Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $zip -CompressionLevel Optimal
Write-Host "Created $zip"

if ($Installer) {
    $iscc = Get-Command iscc.exe -ErrorAction SilentlyContinue
    if (-not $iscc) {
        $candidates = @(
            'C:\Program Files (x86)\Inno Setup 6\ISCC.exe',
            'C:\Program Files\Inno Setup 6\ISCC.exe'
        ) | Where-Object { Test-Path -LiteralPath $_ }
        if ($candidates) { $iscc = Get-Item -LiteralPath $candidates[0] }
    }
    if (-not $iscc) {
        throw 'Inno Setup (ISCC.exe) not found. Install Inno Setup 6 or rerun without -Installer.'
    }
    & $iscc.Source (Join-Path $root 'installer\oxide-studio-publisher.iss')
    if ($LASTEXITCODE -ne 0) { throw 'Inno Setup build failed' }
    Write-Host "Created installer in $(Join-Path $root 'dist')"
}
