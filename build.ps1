$ErrorActionPreference = "Stop"
$cargoBin = "$env:USERPROFILE\.cargo\bin"
$mingwBin = (Get-ChildItem "$env:LOCALAPPDATA\Microsoft\WinGet\Packages\MartinStorsjo.LLVM-MinGW.UCRT*" -Recurse -Filter "dlltool.exe" | Select-Object -First 1).DirectoryName
$env:PATH = "$cargoBin;$mingwBin;$env:PATH"
# Keep the Windows user name out of the published exe (panic messages contain source paths).
$env:RUSTFLAGS = "--remap-path-prefix=$env:USERPROFILE\.cargo=cargo --remap-path-prefix=$env:USERPROFILE\.rustup=rustup --remap-path-prefix=$PSScriptRoot=RustViewer"

Push-Location $PSScriptRoot
try {
    cargo build --release
    Copy-Item "target\release\RustViewer.exe" "RustViewer.exe" -Force
    Write-Host ""
    Write-Host "Build succeeded: $PSScriptRoot\RustViewer.exe" -ForegroundColor Green
} finally {
    Pop-Location
}
