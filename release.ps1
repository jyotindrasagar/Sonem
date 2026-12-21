<#
  Publishes a new Sona version. Every installed copy picks it up by itself.

    .\release.ps1 -Version 2.0.2 -Notes "What changed"

  Steps: set the version, build, test, commit, tag vX.Y.Z, push, and create a
  GitHub release with Sona2.exe, sona.exe, AI_GUIDE.md and SHA256SUMS.txt
  (the updater refuses files whose checksum does not match).
#>
param(
    [Parameter(Mandatory)][string]$Version,
    [string]$Notes = ''
)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw 'Version must look like 2.0.2' }
$env:Path = [Environment]::GetEnvironmentVariable('Path', 'User') + ';' + [Environment]::GetEnvironmentVariable('Path', 'Machine')
if (git status --porcelain) { Write-Host 'Uncommitted changes will be included in the release commit.' }

$toml = Get-Content Cargo.toml -Raw
$toml = $toml -replace '(?m)^version = "\d+\.\d+\.\d+"', "version = `"$Version`""
Set-Content Cargo.toml $toml -NoNewline -Encoding utf8

cargo test -p sona-core --release
if ($LASTEXITCODE) { throw 'tests failed' }
cargo build --release
if ($LASTEXITCODE) { throw 'build failed' }

$out = Join-Path $PSScriptRoot "dist\release-$Version"
New-Item -ItemType Directory -Force $out | Out-Null
Copy-Item target\release\Sona2.exe, target\release\sona.exe, AI_GUIDE.md $out -Force
$files = 'Sona2.exe', 'sona.exe', 'AI_GUIDE.md'
$sums = foreach ($f in $files) { '{0}  {1}' -f (Get-FileHash (Join-Path $out $f) -Algorithm SHA256).Hash.ToLower(), $f }
Set-Content (Join-Path $out 'SHA256SUMS.txt') $sums -Encoding ascii
# Also refresh the local dist copy used by install.ps1.
Copy-Item (Join-Path $out '*') (Join-Path $PSScriptRoot 'dist\Sona2') -Force

git add -A
git commit -m "Release v$Version" | Out-Null
git tag "v$Version"
git push origin HEAD --tags
if ($LASTEXITCODE) { throw 'git push failed' }
if (-not $Notes) { $Notes = "Sona $Version" }
gh release create "v$Version" (Join-Path $out 'Sona2.exe') (Join-Path $out 'sona.exe') (Join-Path $out 'AI_GUIDE.md') (Join-Path $out 'SHA256SUMS.txt') --title "Sona $Version" --notes $Notes
if ($LASTEXITCODE) { throw 'gh release failed' }
Write-Host "Released v$Version. Installed copies update on their next start (or: sona update)."
