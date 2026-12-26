# Baut MIDI Studio und erzeugt in .\dist das portable ZIP und den Installer.
#
#   .\tools\make_dist.ps1              -> Release-Build von Programm und Setup, ZIP, Installer
#   .\tools\make_dist.ps1 -NoBuild     -> vorhandene EXE-Dateien verpacken
#
# Der Installer ist ein eigenes Setup-Programm (Crate setup\, aufgebaut wie das Setup des
# 3D Audio Mixers): midistudio-pack hängt die Programmdateien an MidiStudio-Setup.exe an.
# Nach Änderungen an den Abhängigkeiten vorher die Lizenzliste erneuern:
#   python -E -P tools\third_party_licenses.py
param([switch]$NoBuild)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Set-Location $root

$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
Write-Host "MIDI Studio $version"

# Build-Ordner von Cargo erfragen (gemeinsamer Ordner laut .cargo\config.toml)
$cargo = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
if (-not (Test-Path $cargo)) { $cargo = 'cargo' }
$meta = & $cargo metadata --format-version 1 --no-deps --offline | ConvertFrom-Json
$bin = Join-Path $meta.target_directory 'release'
# Das Setup wird mit statischer Visual-C++-Runtime gebaut: Es startet auch auf Rechnern ohne
# installierte Runtime, und die Deinstallation sperrt keine DLL im Programmordner. Dafür hat es
# einen eigenen Build-Ordner (wxWidgets dort ein zweites Mal, mit /MT, gut 2,5 GB); die
# wxWidgets-Quellen kommen aus dem gemeinsamen Build-Ordner, heruntergeladen wird nichts.
$staticDir = Join-Path (Split-Path $root -Parent) 'shared-target-static'

# Visual-C++-Runtime zum Beilegen (nicht im Repository, kommt aus der VS-Installation)
& (Join-Path $PSScriptRoot 'get_vcruntime.ps1')

$build = Join-Path $root 'build.ps1'
if (-not $NoBuild) {
    & powershell -NoProfile -ExecutionPolicy Bypass -File $build build --release
    if ($LASTEXITCODE -ne 0) { throw "Build fehlgeschlagen ($LASTEXITCODE)" }
    $env:RUSTFLAGS = '-C target-feature=+crt-static'
    $env:WXWIDGETS_DIR = Join-Path $bin 'wxWidgets'
    try {
        & powershell -NoProfile -ExecutionPolicy Bypass -File $build build --release --package midistudio-setup --target-dir $staticDir --jobs 4
        if ($LASTEXITCODE -ne 0) { throw "Build des Setups fehlgeschlagen ($LASTEXITCODE)" }
    } finally {
        Remove-Item Env:\RUSTFLAGS, Env:\WXWIDGETS_DIR -ErrorAction SilentlyContinue
    }
}
$exe = Join-Path $bin 'MidiStudio.exe'
$stub = Join-Path $staticDir 'release\MidiStudio-Setup.exe'
$pack = Join-Path $staticDir 'release\midistudio-pack.exe'
foreach ($f in $exe, $stub, $pack) { if (-not (Test-Path $f)) { throw "$f fehlt" } }
$stubText = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($stub))
if ($stubText -match '(?i)vcruntime140|msvcp140') { throw "$stub braucht die Visual-C++-Runtime (nicht statisch gebaut)" }

$licenses = Join-Path $root 'installer\THIRD-PARTY-LICENSES.txt'
if (-not (Test-Path $licenses)) { throw "$licenses fehlt (python -E -P tools\third_party_licenses.py)" }

$dist = Join-Path $root 'dist'
New-Item -ItemType Directory -Force $dist | Out-Null

# --- Quelltext von LAME (LGPL) ---
# Er muss zu der Fassung gehören, die im Programm steckt: Version und Prüfsumme laut Cargo.lock.
$lgpl = Join-Path $root 'vendor\lgpl-source'
$lock = [IO.File]::ReadAllText((Join-Path $root 'Cargo.lock')).Replace("`r`n", "`n")
$m = [regex]::Match($lock, 'name = "mp3lame-sys"\nversion = "([^"]+)"\nsource = [^\n]+\nchecksum = "([0-9a-f]{64})"')
if (-not $m.Success) { throw 'mp3lame-sys steht nicht in Cargo.lock' }
$crate = Join-Path $lgpl "mp3lame-sys-$($m.Groups[1].Value).crate"
if (-not (Test-Path $crate)) { throw "$crate fehlt: aus %USERPROFILE%\.cargo\registry\cache kopieren und vendor\lgpl-source\README.txt anpassen" }
if ((Get-FileHash $crate).Hash -ne $m.Groups[2].Value) { throw "$crate passt nicht zur Prüfsumme in Cargo.lock" }
$lgplZip = Join-Path $dist "MidiStudio-$version-LGPL-Quelltext.zip"
if (Test-Path $lgplZip) { Remove-Item -Force $lgplZip }
Compress-Archive -Path (Join-Path $lgpl '*') -DestinationPath $lgplZip
Write-Host "LAME-Quelltext (bei jeder Veröffentlichung mit anbieten): $lgplZip"

# --- Portables Paket ---
$name = "MidiStudio-$version-portabel"
$stage = Join-Path $dist $name
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force $stage | Out-Null
Copy-Item $exe $stage
Copy-Item (Join-Path $root 'vendor\vcruntime\*.dll') $stage
Copy-Item (Join-Path $root 'LICENSE'), (Join-Path $root 'NOTICE'), $licenses $stage
Copy-Item (Join-Path $root 'installer\LIESMICH.txt') $stage
Copy-Item (Join-Path $root 'installer\README-en.txt') $stage
$portable = "Diese Datei sorgt dafür, dass MIDI Studio seine Einstellungen in diesem Ordner speichert (settings.json).`r`nZum Installieren lieber den Installer verwenden; dann liegen die Einstellungen unter %APPDATA%\MidiStudio.`r`n"
[IO.File]::WriteAllText((Join-Path $stage 'portable.txt'), $portable, (New-Object Text.UTF8Encoding $true))
$zip = Join-Path $dist "$name.zip"
if (Test-Path $zip) { Remove-Item -Force $zip }
Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $zip
Remove-Item -Recurse -Force $stage
Write-Host "Portabel: $zip"

# --- Installer ---
$setup = Join-Path $dist "MidiStudio-Setup-$version.exe"
& $pack --stub $stub --root $root --exe $exe --version $version --out $setup | Select-Object -Last 2
if ($LASTEXITCODE -ne 0) { throw "midistudio-pack fehlgeschlagen ($LASTEXITCODE)" }
Write-Host "Installer: $setup"
