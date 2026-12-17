$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    $rustInfo = rustc -Vv
    if ($LASTEXITCODE -ne 0 -or -not ($rustInfo -match '^host: x86_64-pc-windows-msvc$')) {
        throw 'Use native x86-64 Windows with the Rust MSVC toolchain and Windows SDK.'
    }
    $compiler = (Get-Command makensis.exe -ErrorAction SilentlyContinue).Source
    if (-not $compiler) {
        $compiler = Join-Path ${env:ProgramFiles(x86)} 'NSIS\makensis.exe'
    }
    if (-not (Test-Path -LiteralPath $compiler)) {
        throw 'Install NSIS before building the installer.'
    }
    cargo build --release --locked --no-default-features
    if ($LASTEXITCODE -ne 0) { throw 'Daemon and CLI build failed.' }
    cargo build --release --locked --manifest-path hopscot-ui/Cargo.toml
    if ($LASTEXITCODE -ne 0) { throw 'Desktop UI build failed.' }

    $match = Select-String -LiteralPath Cargo.toml -Pattern '^version = "(\d+\.\d+\.\d+)"' | Select-Object -First 1
    if (-not $match) { throw 'Could not determine the Hopscot package version.' }
    $version = $match.Matches[0].Groups[1].Value
    $dist = New-Item -ItemType Directory -Force -Path 'dist'
    $installer = Join-Path $dist.FullName 'Hopscot-Setup-x86_64.exe'
    $daemon = Join-Path $root 'target\release\hopscot.exe'
    $gui = Join-Path $root 'hopscot-ui\target\release\hopscot-ui.exe'
    & $compiler /V2 "/DVERSION=$version" "/DOUTPUT=$installer" "/DDAEMON=$daemon" "/DGUI=$gui" 'packaging\windows\hopscot.nsi'
    if ($LASTEXITCODE -ne 0) { throw 'NSIS could not build the setup executable.' }
    $hash = (Get-FileHash -LiteralPath $installer -Algorithm SHA256).Hash.ToLowerInvariant()
    "$hash  Hopscot-Setup-x86_64.exe" | Set-Content -Encoding ascii "$installer.sha256"
    if ($env:GITHUB_OUTPUT) {
        "version=$version" >> $env:GITHUB_OUTPUT
    }
    Write-Host "Built $installer."
} finally {
    Pop-Location
}
