# Dot-source to get cargo + LLVM-MinGW (dlltool / windres) on PATH:  . .\env.ps1
$cargoBin = "$env:USERPROFILE\.cargo\bin"
$mingwBin = (Get-ChildItem "$env:LOCALAPPDATA\Microsoft\WinGet\Packages\MartinStorsjo.LLVM-MinGW.UCRT*" -Recurse -Filter "dlltool.exe" | Select-Object -First 1).DirectoryName
$env:PATH = "$cargoBin;$mingwBin;$env:PATH"
