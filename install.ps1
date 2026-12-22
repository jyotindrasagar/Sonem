<#
  Installs Sonem for the current user (no admin needed).
    - Program: %LOCALAPPDATA%\Programs\Sonem  (SonemApp.exe, sonem.exe, AI_GUIDE.md)
    - Catalog: %LOCALAPPDATA%\Programs\Sonem\Data  (kept on reinstall/update)
    - Adds the folder to your user PATH so `sonem` works in any terminal / AI agent
    - Start menu + desktop shortcuts
  After this, Sonem updates itself from GitHub releases.

  .\install.ps1                 install from .\dist\Sonem (build first)
  .\install.ps1 -Uninstall      remove program + shortcuts (keeps Data)
  .\install.ps1 -Uninstall -RemoveData
#>
param(
    [string]$Source = (Join-Path $PSScriptRoot 'dist\Sonem'),
    [switch]$Uninstall,
    [switch]$RemoveData
)
$ErrorActionPreference = 'Stop'
$Target = Join-Path $env:LOCALAPPDATA 'Programs\Sonem'
$StartMenu = Join-Path ([Environment]::GetFolderPath('Programs')) 'Sonem.lnk'
$Desktop = Join-Path ([Environment]::GetFolderPath('Desktop')) 'Sonem.lnk'

function Set-UserPath([bool]$add) {
    $p = [Environment]::GetEnvironmentVariable('Path', 'User')
    $parts = @($p -split ';' | Where-Object { $_ -and ($_.TrimEnd('\') -ne $Target) })
    $parts = @($parts | Where-Object { $_ -notlike '*\Programs\Sona2' }) # old name
    if ($add) { $parts += $Target }
    [Environment]::SetEnvironmentVariable('Path', ($parts -join ';'), 'User')
}

Get-Process SonemApp, sonem -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$Target\*" } | Stop-Process -Force

if ($Uninstall) {
    foreach ($f in 'SonemApp.exe', 'sonem.exe', 'AI_GUIDE.md', 'update.staged') {
        Remove-Item (Join-Path $Target $f) -Force -ErrorAction SilentlyContinue
        Remove-Item (Join-Path $Target "$f.new") -Force -ErrorAction SilentlyContinue
        Remove-Item (Join-Path $Target "$f.old") -Force -ErrorAction SilentlyContinue
    }
    if ($RemoveData) { Remove-Item (Join-Path $Target 'Data') -Recurse -Force -ErrorAction SilentlyContinue }
    if (-not (Get-ChildItem $Target -ErrorAction SilentlyContinue)) { Remove-Item $Target -ErrorAction SilentlyContinue }
    Remove-Item $StartMenu, $Desktop -ErrorAction SilentlyContinue
    Set-UserPath $false
    Write-Host 'Sonem removed.' (& { if (-not $RemoveData) { "Your catalog is still in $Target\Data." } })
    return
}

foreach ($f in 'SonemApp.exe', 'sonem.exe') {
    if (-not (Test-Path (Join-Path $Source $f))) { throw "Missing $f in $Source. Build first: cargo build --release" }
}
New-Item -ItemType Directory -Force (Join-Path $Target 'Data') | Out-Null

# Sonem was called Sona 2 before version 2.1: bring its catalog along once.
$Old = Join-Path $env:LOCALAPPDATA 'Programs\Sona2'
$NewDb = Join-Path $Target 'Data\sonem.db'
if ((Test-Path "$Old\Data\sona.db") -and -not (Test-Path $NewDb)) {
    if (Get-Process Sona2, sona -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$Old\*" }) { throw 'Close Sona 2 first, then run the installer again.' }
    foreach ($s in '-wal', '') { # the main file last: its presence marks the copy complete
        if (Test-Path "$Old\Data\sona.db$s") { Copy-Item "$Old\Data\sona.db$s" "$NewDb$s" }
    }
    Write-Host 'Copied the Sona 2 catalog. The old folder is untouched.'
}
foreach ($f in 'SonemApp.exe', 'sonem.exe', 'AI_GUIDE.md') {
    $src = Join-Path $Source $f
    if (Test-Path $src) { Copy-Item $src (Join-Path $Target $f) -Force }
}
Set-UserPath $true
foreach ($d in 'Programs', 'Desktop') { # shortcuts under the old name
    Remove-Item (Join-Path ([Environment]::GetFolderPath($d)) 'Sona 2.lnk') -ErrorAction SilentlyContinue
}

$shell = New-Object -ComObject WScript.Shell
foreach ($lnk in $StartMenu, $Desktop) {
    $s = $shell.CreateShortcut($lnk)
    $s.TargetPath = Join-Path $Target 'SonemApp.exe'
    $s.WorkingDirectory = $Target
    $s.Description = 'Sonem sound library'
    $s.Save()
}
$ver = & (Join-Path $Target 'sonem.exe') version
Write-Host "Installed $ver to $Target"
Write-Host "Open 'Sonem' from the Start menu or desktop. New terminals can run: sonem map"
