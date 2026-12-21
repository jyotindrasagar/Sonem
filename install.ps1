<#
  Installs Sona 2 for the current user (no admin needed).
    - Program: %LOCALAPPDATA%\Programs\Sona2  (Sona2.exe, sona.exe, AI_GUIDE.md)
    - Catalog: %LOCALAPPDATA%\Programs\Sona2\Data  (kept on reinstall/update)
    - Adds the folder to your user PATH so `sona` works in any terminal / AI agent
    - Start menu + desktop shortcuts
  After this, Sona updates itself from GitHub releases.

  .\install.ps1                 install from .\dist\Sona2 (build first)
  .\install.ps1 -Uninstall      remove program + shortcuts (keeps Data)
  .\install.ps1 -Uninstall -RemoveData
#>
param(
    [string]$Source = (Join-Path $PSScriptRoot 'dist\Sona2'),
    [switch]$Uninstall,
    [switch]$RemoveData
)
$ErrorActionPreference = 'Stop'
$Target = Join-Path $env:LOCALAPPDATA 'Programs\Sona2'
$StartMenu = Join-Path ([Environment]::GetFolderPath('Programs')) 'Sona 2.lnk'
$Desktop = Join-Path ([Environment]::GetFolderPath('Desktop')) 'Sona 2.lnk'

function Set-UserPath([bool]$add) {
    $p = [Environment]::GetEnvironmentVariable('Path', 'User')
    $parts = @($p -split ';' | Where-Object { $_ -and ($_.TrimEnd('\') -ne $Target) })
    if ($add) { $parts += $Target }
    [Environment]::SetEnvironmentVariable('Path', ($parts -join ';'), 'User')
}

Get-Process Sona2 -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$Target*" } | Stop-Process -Force

if ($Uninstall) {
    foreach ($f in 'Sona2.exe', 'sona.exe', 'AI_GUIDE.md', 'update.staged') {
        Remove-Item (Join-Path $Target $f) -Force -ErrorAction SilentlyContinue
        Remove-Item (Join-Path $Target "$f.new") -Force -ErrorAction SilentlyContinue
        Remove-Item (Join-Path $Target "$f.old") -Force -ErrorAction SilentlyContinue
    }
    if ($RemoveData) { Remove-Item (Join-Path $Target 'Data') -Recurse -Force -ErrorAction SilentlyContinue }
    if (-not (Get-ChildItem $Target -ErrorAction SilentlyContinue)) { Remove-Item $Target -ErrorAction SilentlyContinue }
    Remove-Item $StartMenu, $Desktop -ErrorAction SilentlyContinue
    Set-UserPath $false
    Write-Host 'Sona 2 removed.' (& { if (-not $RemoveData) { "Your catalog is still in $Target\Data." } })
    return
}

foreach ($f in 'Sona2.exe', 'sona.exe') {
    if (-not (Test-Path (Join-Path $Source $f))) { throw "Missing $f in $Source. Build first: cargo build --release" }
}
New-Item -ItemType Directory -Force (Join-Path $Target 'Data') | Out-Null
foreach ($f in 'Sona2.exe', 'sona.exe', 'AI_GUIDE.md') {
    $src = Join-Path $Source $f
    if (Test-Path $src) { Copy-Item $src (Join-Path $Target $f) -Force }
}
Set-UserPath $true

$shell = New-Object -ComObject WScript.Shell
foreach ($lnk in $StartMenu, $Desktop) {
    $s = $shell.CreateShortcut($lnk)
    $s.TargetPath = Join-Path $Target 'Sona2.exe'
    $s.WorkingDirectory = $Target
    $s.Description = 'Sona 2 sound library'
    $s.Save()
}
$ver = & (Join-Path $Target 'sona.exe') version
Write-Host "Installed $ver to $Target"
Write-Host "Open 'Sona 2' from the Start menu or desktop. New terminals can run: sona map"
