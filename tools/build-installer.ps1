# Builds the Windows installer of Plume in target/plume-release/release/bundle/nsis.
# Needs the Tauri command-line tool: npm install --prefix target/installer-tools @tauri-apps/cli@2.13.1
# The first run also downloads NSIS, which makes the installer.
param(
    # Builds "Plume Test", with its own settings folder, to try a first start.
    [switch]$Test
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$tauri = Join-Path $root 'target\installer-tools\node_modules\@tauri-apps\cli\tauri.js'
if (-not (Test-Path $tauri)) { throw "The Tauri command-line tool is missing: see the top of $PSCommandPath" }

# Error messages carry the paths of the sources. Without this they would name the person who
# builds, as the home folder does.
$cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME '.cargo' }
$rustup = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { Join-Path $HOME '.rustup' }
$flags = @("--remap-path-prefix=$HOME=home", "--remap-path-prefix=$cargo=cargo",
    "--remap-path-prefix=$rustup=rustup", "--remap-path-prefix=$root=plume",
    '-Clink-arg=/PDBALTPATH:%_PDB%',
    # Carries the C++ runtime of Microsoft, which a new PC may not have.
    '-Ctarget-feature=+crt-static')
$before = $env:CARGO_ENCODED_RUSTFLAGS, $env:CARGO_TARGET_DIR
$env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f
$env:CARGO_TARGET_DIR = Join-Path $root 'target\plume-release'
$notices = Join-Path $root 'target\installer-tools\licences'
& node (Join-Path $PSScriptRoot 'third-party-notices.mjs') $notices
if ($LASTEXITCODE) { throw 'A component cannot be distributed yet: see above.' }
$resources = @{}
foreach ($page in 'third-party-notices.html', 'rust-library-notices.html') {
    $resources["../../../target/installer-tools/licences/$page"] = "licences/$page"
}
$settings = @{ bundle = @{ resources = $resources } }
if ($Test) {
    $settings.productName = 'Plume Test'
    $settings.identifier = 'io.github.fveilly.plume.test'
}
$config = Join-Path $root 'target\installer-tools\config.json'
[IO.File]::WriteAllText($config, (ConvertTo-Json $settings -Depth 5))
$options = 'build', '--ci', '--config', $config
Push-Location (Join-Path $root 'apps\desktop')
try {
    & node $tauri @options -- --locked
    if ($LASTEXITCODE) { throw 'The build failed.' }
} finally {
    Pop-Location
    $env:CARGO_ENCODED_RUSTFLAGS, $env:CARGO_TARGET_DIR = $before
}

$app = Join-Path $root 'target\plume-release\release\plume-desktop.exe'
$text = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes($app))
foreach ($path in $HOME, $HOME.Replace('\', '/')) {
    if ($text.IndexOf($path, [StringComparison]::OrdinalIgnoreCase) -ge 0) { throw "The app names the folder $path" }
}
if ($text -match 'VCRUNTIME140') { throw 'The app needs the C++ runtime of Microsoft, which a new PC may not have.' }
Get-ChildItem (Join-Path $root 'target\plume-release\release\bundle\nsis\*.exe') |
    ForEach-Object { '{0}  {1:N1} MB  {2}' -f (Get-FileHash $_).Hash, ($_.Length / 1MB), $_.Name }
