# Makes the copy of Disc Harbor to put on another computer:
#   dist\Disc Harbor <version>\  (Disc Harbor.exe, its Hi-MD writer, Read me.txt, licences)
#   dist\DiscHarbor-<version>-windows-x64.zip  (the same, zipped)
# Run it with "Make package.cmd" (double-click), or:
#   powershell -ExecutionPolicy Bypass -File packaging\package.ps1
#
# The Hi-MD writer (disc-harbor-himd.exe) is a separate program under the
# GPL version 2 only (it's ported from himd-js); Disc Harbor runs it and
# talks to it through job files. Both go in the same folder. See LICENSES.md.

$ErrorActionPreference = 'Stop'
$app = Split-Path -Parent $PSScriptRoot
Set-Location $app

$version = (Select-String -Path 'Cargo.toml' -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
Write-Host "Building Disc Harbor $version (release)... this takes a few minutes the first time."
cargo build --release --locked --workspace
if ($LASTEXITCODE -ne 0) { throw 'The build failed (see above).' }

$dist = Join-Path $app 'dist'
$folder = Join-Path $dist "Disc Harbor $version"
$zip = Join-Path $dist "DiscHarbor-$version-windows-x64.zip"
if (Test-Path $folder) { Remove-Item -Recurse -Force $folder }
if (Test-Path $zip) { Remove-Item -Force $zip }
$lic = Join-Path $folder 'Licences'
New-Item -ItemType Directory -Force (Join-Path $lic 'atracdenc') | Out-Null
New-Item -ItemType Directory -Force (Join-Path $lic 'Hi-MD writer') | Out-Null

Copy-Item 'target\release\disc-harbor.exe' (Join-Path $folder 'Disc Harbor.exe')
Copy-Item 'target\release\disc-harbor-himd.exe' $folder
Copy-Item 'packaging\Read me.txt' $folder
Copy-Item 'LICENSE' (Join-Path $lic 'Disc Harbor - GPL-3.0.txt')
Copy-Item 'licenses\THIRD-PARTY-LICENSES.txt' $lic
Copy-Item 'third_party\atracdenc\LICENSE', 'third_party\atracdenc\LICENSE-libgha', 'third_party\atracdenc\NOTICE.txt' (Join-Path $lic 'atracdenc')
Copy-Item 'himd-writer\LICENSE' (Join-Path $lic 'Hi-MD writer\disc-harbor-himd - GPL-2.0.txt')
Copy-Item 'himd-writer\NOTICE.txt' (Join-Path $lic 'Hi-MD writer')

Compress-Archive -Path $folder -DestinationPath $zip
$mb = [math]::Round((Get-Item $zip).Length / 1MB, 1)
Write-Host ""
Write-Host "Done: $zip ($mb MB)"
Write-Host "Copy it to the other computer, unzip it and double-click Disc Harbor.exe (see Read me.txt)."
