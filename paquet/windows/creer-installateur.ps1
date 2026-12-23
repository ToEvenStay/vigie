# Construit dist\Vigie-Setup.exe. Il faut Rust, le SDK Windows et Inno Setup 6.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-Location (Join-Path $PSScriptRoot '..\..')

# Sans les chemins de la machine de construction, ni dépendance à installer.
$cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$HOME\.cargo" }
$flags = "--remap-path-prefix=$cargo=cargo", "--remap-path-prefix=$PWD=vigie", '-Ctarget-feature=+crt-static'
$env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f
cargo build --release --locked

& "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" /Qp paquet\windows\installateur.iss
$hash = (Get-FileHash dist\Vigie-Setup.exe -Algorithm SHA256).Hash.ToLower()
Set-Content dist\Vigie-Setup.exe.sha256 "$hash  Vigie-Setup.exe" -NoNewline:$false
Get-Item target\release\vigie.exe, dist\Vigie-Setup.exe | Format-Table Name, Length
