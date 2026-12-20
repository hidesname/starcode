param(
    [string]$Version = "",
    [switch]$SkipBuild,
    [switch]$SkipInstaller
)

$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $repoRoot

# Refresh User+Machine PATH so rustc/cargo/MinGW/Inno Setup are always visible.
$userPath = [Environment]::GetEnvironmentVariable("Path", "User")
$machPath = [Environment]::GetEnvironmentVariable("Path", "Machine")
$env:PATH = "$repoRoot\.star-toolchain\bin;$env:USERPROFILE\.cargo\bin;$userPath;$machPath"

# Read version from workspace Cargo.toml when not explicitly provided.
if (-not $Version) {
    $cargoToml = Get-Content (Join-Path $repoRoot "Cargo.toml") -Raw
    if ($cargoToml -match '(?m)^\s*version\s*=\s*"([^"]+)"') {
        $Version = $Matches[1]
    } else {
        $Version = "0.2.0"
    }
}

$gitSha = (& git rev-parse HEAD 2>$null)
if ($gitSha) {
    $env:STAR_CODE_BUILD_SHA = $gitSha.Trim()
}

if (-not $SkipBuild) {
    Write-Host "[Star Code] Building release desktop binary (v$Version)..."
    & cargo build --release -p star-desktop
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build --release -p star-desktop failed (exit $LASTEXITCODE)"
    }
}

$distDir = Join-Path $repoRoot "dist"
$stageDir = Join-Path $distDir "star-code-windows-x64"
if (Test-Path $stageDir) {
    Remove-Item -Path $stageDir -Recurse -Force
}
New-Item -ItemType Directory -Force -Path $stageDir | Out-Null

$builtExe = Join-Path $repoRoot "target\release\star-code.exe"
if (-not (Test-Path $builtExe)) {
    throw "Release binary not found at $builtExe"
}

Copy-Item -Path $builtExe -Destination (Join-Path $stageDir "Star Code.exe") -Force
Copy-Item -Path (Join-Path $repoRoot "web") -Destination (Join-Path $stageDir "web") -Recurse -Force
Copy-Item -Path (Join-Path $repoRoot "LICENSE") -Destination (Join-Path $stageDir "LICENSE") -Force
Copy-Item -Path (Join-Path $repoRoot "README.md") -Destination (Join-Path $stageDir "README.md") -Force

# GNU builds dynamically link WebView2Loader.dll; MSVC builds link WebView2LoaderStatic.lib.
$isGnuHost = ((& rustc -vV 2>$null) -join "`n") -match 'host:\s+\S+-gnu'
if ($isGnuHost) {
    $wv2Dll = Get-ChildItem -Path (Join-Path $repoRoot "target\release\build") -Recurse -Filter "WebView2Loader.dll" -ErrorAction SilentlyContinue |
        Where-Object { $_.DirectoryName -match '[\\/]x64$' } |
        Sort-Object LastWriteTimeUtc -Descending |
        Select-Object -First 1
    if ($wv2Dll) {
        Copy-Item -Path $wv2Dll.FullName -Destination (Join-Path $stageDir "WebView2Loader.dll") -Force
        Write-Host "[Star Code] Bundled WebView2Loader.dll (dynamic GNU link)"
    }
}

$zipPath = Join-Path $distDir "star-code-windows-x64.zip"
if (Test-Path $zipPath) { Remove-Item -Path $zipPath -Force }
Compress-Archive -Path "$stageDir\*" -DestinationPath $zipPath -Force
Write-Host "[Star Code] Packaged portable zip: $zipPath"

$setupPath = Join-Path $distDir "StarCode-Setup-x64.exe"
if (-not $SkipInstaller) {
    $iscc = Get-Command ISCC.exe -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source
    if (-not $iscc) {
        foreach ($cand in @(
            "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe",
            "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
            "C:\Program Files\Inno Setup 6\ISCC.exe"
        )) {
            if (Test-Path $cand) { $iscc = $cand; break }
        }
    }
    if (-not $iscc) {
        throw "Inno Setup 6 (ISCC.exe) not found. Install JRSoftware.InnoSetup or pass -SkipInstaller."
    }

    $issPath = Join-Path $repoRoot "installer\starcode.iss"
    Write-Host "[Star Code] Compiling Windows installer via $iscc..."
    & $iscc "/DAppVersion=$Version" "/DStageDir=$stageDir" "/DOutputDir=$distDir" $issPath
    if ($LASTEXITCODE -ne 0) {
        throw "ISCC.exe failed (exit $LASTEXITCODE)"
    }
    Write-Host "[Star Code] Built installer: $setupPath"
}

$sumLines = @()
foreach ($artifact in @($setupPath, $zipPath)) {
    if (Test-Path $artifact) {
        $hash = (Get-FileHash -Path $artifact -Algorithm SHA256).Hash.ToLowerInvariant()
        $name = Split-Path -Leaf $artifact
        $sumLines += "$hash  $name"
    }
}
$sumsPath = Join-Path $distDir "SHA256SUMS.txt"
($sumLines -join "`n") + "`n" | Set-Content -Path $sumsPath -Encoding ascii -NoNewline
Write-Host "[Star Code] Wrote checksums: $sumsPath"
$sumLines | ForEach-Object { Write-Host "  $_" }
