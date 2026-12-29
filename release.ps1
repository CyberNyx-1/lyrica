# Makes the Lyrica program to give to other people: small, without debugging information
# and without the name of the person who built it. Run it in this folder.
# The program ends up in target\publish\release\lyrica.exe, apart from the everyday builds,
# so it can be made while Lyrica is open.
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
$cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$env:USERPROFILE\.cargo" }
$before = $env:RUSTFLAGS
# These replace the settings in .cargo\config.toml, so the helper is named again.
# The last matching rule wins, so the widest folder comes first.
$env:RUSTFLAGS = @(
    '-Cdlltool=C:/msys64/ucrt64/bin/dlltool.exe'
    "--remap-path-prefix=$env:USERPROFILE=home"
    "--remap-path-prefix=$PSScriptRoot=lyrica"
    "--remap-path-prefix=$cargo=cargo"
) -join ' '
cargo build --release --locked --target-dir target\publish
$result = $LASTEXITCODE
$env:RUSTFLAGS = $before
if ($result -ne 0) {
    Write-Host 'The build failed. Any program in target\publish is an older one.'
    exit $result
}
