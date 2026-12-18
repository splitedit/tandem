# Downloads the two helper programs Tandem bundles, checks each against its pinned SHA-256 and puts
# them where Tauri's externalBin expects them (app/src-tauri/binaries/<name>-<target>.exe).
# Run from the repository root:  pwsh scripts/fetch-helpers.ps1
$ErrorActionPreference = 'Stop'
$bin = Join-Path $PSScriptRoot '..\app\src-tauri\binaries'
New-Item -ItemType Directory -Force -Path $bin | Out-Null
$tmp = Join-Path ([IO.Path]::GetTempPath()) ('tandem-helpers-' + [guid]::NewGuid())
New-Item -ItemType Directory -Force -Path $tmp | Out-Null

function Get-Checked($url, $file, $sha) {
    Invoke-WebRequest -Uri $url -OutFile $file -UseBasicParsing
    $got = (Get-FileHash -Algorithm SHA256 $file).Hash.ToLower()
    if ($got -ne $sha) { throw "Checksum mismatch for $url : got $got, expected $sha" }
}

# agent-desktop 1.4.1 (Apache-2.0) https://github.com/vercel-labs/agent-desktop
$adTar = Join-Path $tmp 'agent-desktop.tar.gz'
Get-Checked 'https://github.com/vercel-labs/agent-desktop/releases/download/v1.4.1/agent-desktop-v1.4.1-x86_64-pc-windows-msvc.tar.gz' $adTar '6eedf935ad62b73bd8fe2ce029d870694455f9a0b26bc5a548d4e0eebf8a0f7d'
$adDir = Join-Path $tmp 'ad'
New-Item -ItemType Directory -Force -Path $adDir | Out-Null
tar -xzf $adTar -C $adDir
$adExe = Get-ChildItem -Path $adDir -Recurse -Filter 'agent-desktop.exe' | Select-Object -First 1
if (-not $adExe) { throw 'agent-desktop.exe was not in the archive' }
Copy-Item $adExe.FullName (Join-Path $bin 'agent-desktop-x86_64-pc-windows-msvc.exe') -Force

# agent-browser 0.45.1 (Apache-2.0) https://github.com/vercel-labs/agent-browser
Get-Checked 'https://github.com/vercel-labs/agent-browser/releases/download/v0.45.1/agent-browser-win32-x64.exe' (Join-Path $bin 'agent-browser-x86_64-pc-windows-msvc.exe') 'a90d64f8b010b0fcba570b4835ccbf8e5b6ca3b0ac9bc325ecb03fa96b19fa29'

Remove-Item -Recurse -Force $tmp
Get-ChildItem $bin
