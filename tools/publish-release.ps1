# Builds the release package that VoxForge's auto-updater downloads:
#   publish\VoxForge-win-x64.zip and publish\VoxForge-win-x64.zip.sha256
# With -Upload, also creates the GitHub release vX.Y.Z (needs the GitHub CLI, logged in).
# Bump `version` in Cargo.toml before each release.
param([switch]$Upload)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$manifest = Join-Path $root 'Cargo.toml'
$version = [regex]::Match((Get-Content $manifest -Raw), '(?m)^version\s*=\s*"(\d+\.\d+\.\d+)"').Groups[1].Value
if (-not $version) { throw 'No version found in Cargo.toml' }
$out = Join-Path $root 'publish'
$app = Join-Path $out 'app'
$zip = Join-Path $out 'VoxForge-win-x64.zip'

cargo build --release --locked --manifest-path $manifest
if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }

if (Test-Path $out) { Remove-Item $out -Recurse -Force }
New-Item -ItemType Directory $app | Out-Null
Copy-Item (Join-Path $root 'target\release\VoxForge.exe') $app

# VoxForge 0.5 and 0.6 (.NET) only accept an update holding a VoxForge.dll of the announced version.
# This empty one lets them move to the Rust version, which deletes it at its first start.
Add-Type -OutputAssembly (Join-Path $app 'VoxForge.dll') -OutputType Library -TypeDefinition @"
[assembly: System.Reflection.AssemblyVersion("$version.0")]
[assembly: System.Reflection.AssemblyFileVersion("$version.0")]
public static class VoxForgeVersion { }
"@

Compress-Archive -Path (Join-Path $app '*') -DestinationPath $zip
$hash = (Get-FileHash $zip -Algorithm SHA256).Hash
"$hash  VoxForge-win-x64.zip" | Set-Content -Encoding ascii "$zip.sha256"
Write-Host "VoxForge v$version packaged: $zip"

if ($Upload) {
    gh release create "v$version" $zip "$zip.sha256" --repo ArachnoMLK/VoxForge --title "VoxForge v$version" --generate-notes
    if ($LASTEXITCODE -ne 0) { throw 'gh release create failed' }
}
