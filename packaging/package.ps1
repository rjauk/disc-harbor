# Makes the copy of Disc Harbor to put on another computer:
#   dist\Disc Harbor <version>\  (Disc Harbor.exe, Read me.txt, Licences)
#   dist\DiscHarbor-<version>-windows.zip  (the same, zipped)
# Run it with "Make package.cmd" (double-click), or:
#   powershell -ExecutionPolicy Bypass -File packaging\package.ps1

$ErrorActionPreference = 'Stop'
$app = Split-Path -Parent $PSScriptRoot
Set-Location $app

$version = (Select-String -Path 'Cargo.toml' -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
Write-Host "Building Disc Harbor $version (release)... this takes a few minutes the first time."
cargo build --release
if ($LASTEXITCODE -ne 0) { throw 'The build failed (see above).' }

$dist = Join-Path $app 'dist'
$folder = Join-Path $dist "Disc Harbor $version"
$zip = Join-Path $dist "DiscHarbor-$version-windows-x64.zip"
if (Test-Path $folder) { Remove-Item -Recurse -Force $folder }
if (Test-Path $zip) { Remove-Item -Force $zip }
New-Item -ItemType Directory -Force (Join-Path $folder 'Licences\atracdenc') | Out-Null

Copy-Item 'target\release\disc-harbor.exe' (Join-Path $folder 'Disc Harbor.exe')
Copy-Item 'packaging\Read me.txt' $folder
Copy-Item 'third_party\atracdenc\LICENSE', 'third_party\atracdenc\LICENSE-libgha', 'third_party\atracdenc\NOTICE.txt' (Join-Path $folder 'Licences\atracdenc')
if (Test-Path 'third_party\himd-js') {
    New-Item -ItemType Directory -Force (Join-Path $folder 'Licences\himd-js') | Out-Null
    Copy-Item 'third_party\himd-js\*' (Join-Path $folder 'Licences\himd-js')
}
if (Test-Path 'vendor\minidisc') {
    New-Item -ItemType Directory -Force (Join-Path $folder 'Licences\minidisc') | Out-Null
    Get-ChildItem 'vendor\minidisc' -File | Where-Object { $_.Name -match '^(LICEN[CS]E|COPYING|NOTICE)' } | Copy-Item -Destination (Join-Path $folder 'Licences\minidisc')
}

Compress-Archive -Path $folder -DestinationPath $zip
$mb = [math]::Round((Get-Item $zip).Length / 1MB, 1)
Write-Host ""
Write-Host "Done: $zip ($mb MB)"
Write-Host "Copy it to the other computer, unzip it and double-click Disc Harbor.exe (see Read me.txt)."
