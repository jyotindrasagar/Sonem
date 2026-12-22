<#
  Publishes a new Sonem version. Every installed copy picks it up by itself.

    .\release.ps1 -Version 2.0.2 -Notes "What changed"                 Windows only
    .\release.ps1 -Version 2.0.2 -Notes "What changed" -AllPlatforms   also macOS and Linux

  Windows is released first. GitHub then adds the installer and, with
  -AllPlatforms, the macOS and Linux versions (about 20 minutes). Copies on a
  system that is left out keep their version. Keep PLATFORMS.md up to date.

  Steps: set the version, build, test, commit, tag vX.Y.Z, push, and create a
  GitHub release with SonemApp.exe, sonem.exe, AI_GUIDE.md and SHA256SUMS.txt
  (the updater refuses files whose checksum does not match).
#>
param(
    [Parameter(Mandatory)][string]$Version,
    [string]$Notes = '',
    [switch]$AllPlatforms
)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
$env:RUSTUP_TOOLCHAIN = 'stable-x86_64-pc-windows-gnu'
if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw 'Version must look like 2.0.2' }
$env:Path = [Environment]::GetEnvironmentVariable('Path', 'User') + ';' + [Environment]::GetEnvironmentVariable('Path', 'Machine')
if (git status --porcelain) { Write-Host 'Uncommitted changes will be included in the release commit.' }

$toml = Get-Content Cargo.toml -Raw
$toml = $toml -replace '(?m)^version = "\d+\.\d+\.\d+"', "version = `"$Version`""
Set-Content Cargo.toml $toml -NoNewline -Encoding utf8

# Keep this PC's folder and user names out of the programs.
$sep = [string][char]0x1f
$env:CARGO_ENCODED_RUSTFLAGS = ("--remap-path-prefix=$env:USERPROFILE\.cargo=cargo", "--remap-path-prefix=$env:USERPROFILE\.rustup=rustup", "--remap-path-prefix=$PSScriptRoot=sonem") -join $sep

cargo test --workspace --release
if ($LASTEXITCODE) { throw 'tests failed' }
cargo build --release
if ($LASTEXITCODE) { throw 'build failed' }

$out = Join-Path $PSScriptRoot "dist\release-$Version"
New-Item -ItemType Directory -Force $out, (Join-Path $PSScriptRoot 'dist\Sonem') | Out-Null
Copy-Item target\release\SonemApp.exe, target\release\sonem.exe, AI_GUIDE.md $out -Force
$files = 'SonemApp.exe', 'sonem.exe', 'AI_GUIDE.md'
$sums = foreach ($f in $files) { '{0}  {1}' -f (Get-FileHash (Join-Path $out $f) -Algorithm SHA256).Hash.ToLower(), $f }
Set-Content (Join-Path $out 'SHA256SUMS.txt') $sums -Encoding ascii
# Also refresh the local dist copy used by install.ps1.
Copy-Item (Join-Path $out '*') (Join-Path $PSScriptRoot 'dist\Sonem') -Force

git add -A
git commit -m "Release v$Version" | Out-Null
git tag "v$Version"
git push origin HEAD --tags
if ($LASTEXITCODE) { throw 'git push failed' }
if (-not $Notes) { $Notes = "Sonem $Version" }
# Through a file: Windows PowerShell breaks arguments that contain quotes.
$notesFile = Join-Path $out 'notes.md'
[IO.File]::WriteAllText($notesFile, $Notes)
gh release create "v$Version" (Join-Path $out 'SonemApp.exe') (Join-Path $out 'sonem.exe') (Join-Path $out 'AI_GUIDE.md') (Join-Path $out 'SHA256SUMS.txt') --title "Sonem $Version" --notes-file $notesFile
if ($LASTEXITCODE) { throw 'gh release failed' }
$platforms = if ($AllPlatforms) { 'windows linux mac' } else { 'windows' }
gh workflow run build.yml -f "platforms=$platforms" -f "tag=v$Version"
if ($LASTEXITCODE) { Write-Warning "The release is out, but GitHub did not start the build for: $platforms" }
Write-Host "Released v$Version. Installed copies update on their next start (or: sonem update)."
