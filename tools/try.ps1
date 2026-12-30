# Builds the app from the current sources and opens it, without an installer.
# It shares its settings with the installed app. The first run takes a few minutes, the next
# ones a few seconds. Make a shortcut to it with: powershell -File tools/try.ps1 -Shortcut
param(
    # Puts "Plume (dev)" on the desktop instead of opening the app.
    [switch]$Shortcut
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$target = Join-Path $root 'target\plume-dev'
$app = Join-Path $target 'debug\plume-desktop.exe'

if ($Shortcut) {
    $file = Join-Path ([Environment]::GetFolderPath('Desktop')) 'Plume (dev).lnk'
    $link = (New-Object -ComObject WScript.Shell).CreateShortcut($file)
    $link.TargetPath = Join-Path $PSHOME 'powershell.exe'
    $link.Arguments = "-NoProfile -ExecutionPolicy Bypass -File `"$PSCommandPath`""
    $link.WorkingDirectory = $root
    $link.IconLocation = Join-Path $root 'apps\desktop\src-tauri\icons\icon.ico'
    $link.Save()
    "Created $file"
    return
}

# Windows locks the file of an app that runs, and closing it here could lose text.
while (Get-Process plume-desktop -ErrorAction SilentlyContinue | Where-Object Path -eq $app) {
    Read-Host 'Plume (dev) is open. Close it, then press Enter'
}
Write-Host 'Building the latest changes...'
& cargo build --locked --manifest-path (Join-Path $root 'apps\desktop\src-tauri\Cargo.toml') --target-dir $target
if ($LASTEXITCODE) {
    Read-Host 'The build failed: see above. Press Enter to close'
    exit 1
}
# A build for development would open a console next to the app.
$start = New-Object Diagnostics.ProcessStartInfo $app
$start.UseShellExecute = $false
$start.CreateNoWindow = $true
$start.WorkingDirectory = $root
[void][Diagnostics.Process]::Start($start)
