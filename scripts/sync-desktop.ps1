param(
    [switch]$Release,
    [switch]$NoLaunch,
    [switch]$Watch
)

$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $repoRoot

$env:PATH = "$repoRoot\.star-toolchain\bin;$env:USERPROFILE\.cargo\bin;$env:PATH"
$sysroot = (& rustc --print sysroot).Trim()
if (-not $sysroot) { throw "rustc --print sysroot failed" }

$tools = Join-Path $sysroot "lib\rustlib\x86_64-pc-windows-gnu\bin"
$zigcc = Join-Path $repoRoot ".star-toolchain\bin\zigcc.exe"
if (Test-Path $zigcc) {
    $env:CC_x86_64_pc_windows_gnu = $zigcc
    $env:AR_x86_64_pc_windows_gnu = Join-Path $tools "llvm-ar.exe"
}

$profile = if ($Release) { 'release' } else { 'debug' }
$builtExe = Join-Path $repoRoot "target\$profile\star-code.exe"
$appExe = Join-Path $repoRoot "Star Code.exe"

function Build-And-Sync {
    param([bool]$LaunchAfter)

    Write-Host "[Star Code] Compiling native desktop app ($profile)..."
    $cargoArgs = @('build', '-p', 'star-desktop')
    if ($Release) { $cargoArgs += '--release' }
    & cargo @cargoArgs
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build -p star-desktop failed (exit $LASTEXITCODE)"
    }

    # Close any running Star Code.exe instance before replacing the binary.
    $running = Get-Process -ErrorAction SilentlyContinue | Where-Object {
        try { $_.Path -eq $appExe -or $_.Path -eq $builtExe } catch { $false }
    }
    if ($running) {
        Write-Host "[Star Code] Closing running desktop app to apply update..."
        $running | ForEach-Object {
            $_.CloseMainWindow() | Out-Null
        }
        Start-Sleep -Milliseconds 350
        $running | Where-Object { -not $_.HasExited } | Stop-Process -Force -ErrorAction SilentlyContinue
        Start-Sleep -Milliseconds 150
    }

    Copy-Item -Path $builtExe -Destination $appExe -Force
    Write-Host "[Star Code] Updated: $appExe"

    # GNU toolchains dynamically link WebView2Loader.dll; keep it beside Star Code.exe.
    $wv2Dll = Get-ChildItem -Path (Join-Path $repoRoot "target\$profile\build") -Recurse -Filter "WebView2Loader.dll" -ErrorAction SilentlyContinue |
        Where-Object { $_.DirectoryName -match '[\\/]x64$' } |
        Sort-Object LastWriteTimeUtc -Descending |
        Select-Object -First 1
    if ($wv2Dll) {
        $destDll = Join-Path $repoRoot "WebView2Loader.dll"
        Copy-Item -Path $wv2Dll.FullName -Destination $destDll -Force
        Write-Host "[Star Code] Synced: $destDll"
    }

    if ($LaunchAfter) {
        Start-Process -FilePath $appExe -WorkingDirectory $repoRoot
        Write-Host "[Star Code] Desktop app launched."
    }
}

function Get-RustStamp {
    $files = @()
    $rootCargo = Join-Path $repoRoot "Cargo.toml"
    if (Test-Path $rootCargo) { $files += Get-Item $rootCargo }
    $cratesDir = Join-Path $repoRoot "crates"
    if (Test-Path $cratesDir) {
        $files += Get-ChildItem -Path $cratesDir -Recurse -File | Where-Object {
            $_.Extension -in @('.rs', '.toml', '.rgba', '.ico')
        }
    }
    $lines = $files | Sort-Object FullName | ForEach-Object {
        "$($_.FullName)|$($_.Length)|$($_.LastWriteTimeUtc.Ticks)"
    }
    return ($lines -join "`n")
}

Build-And-Sync -LaunchAfter:(-not $NoLaunch)

if ($Watch) {
    Write-Host "[Star Code] Watching Rust crates for changes (web/ changes auto-reload live inside the app). Press Ctrl+C to stop."
    $last = Get-RustStamp
    while ($true) {
        Start-Sleep -Milliseconds 800
        $curr = Get-RustStamp
        if ($curr -ne $last) {
            $last = $curr
            Write-Host "[Star Code] Rust change detected -> rebuilding & relaunching app..."
            try {
                Build-And-Sync -LaunchAfter:$true
            } catch {
                Write-Warning $_.Exception.Message
            }
        }
    }
}
