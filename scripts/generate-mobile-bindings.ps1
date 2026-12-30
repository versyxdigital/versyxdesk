<#
.SYNOPSIS
    Deterministically generates Swift and/or Kotlin UniFFI bindings from `versyxdesk-mobile-core`.

.DESCRIPTION
    Builds the host `versyxdesk-mobile-core` cdylib (unless `-SkipBuild` is passed) and invokes
    `uniffi-bindgen` (`--features cli`) to emit fresh Swift bindings (`versyxdesk_mobile_core.swift`,
    `versyxdesk_mobile_coreFFI.h`, `versyxdesk_mobile_coreFFI.modulemap`) and/or Kotlin bindings
    (`uniffi/versyxdesk_mobile_core/versyxdesk_mobile_core.kt`).

.EXAMPLE
    pwsh -File scripts/generate-mobile-bindings.ps1
    pwsh -File scripts/generate-mobile-bindings.ps1 -Profile release -SwiftOnly
    pwsh -File scripts/generate-mobile-bindings.ps1 -KotlinOnly -KotlinOut "$env:TEMP/vxd-kotlin"
#>
[CmdletBinding()]
param(
    [ValidateSet("debug", "release")]
    [string]$Profile = "debug",
    [string]$SwiftOut = "",
    [string]$KotlinOut = "",
    [switch]$SwiftOnly,
    [switch]$KotlinOnly,
    [switch]$SkipBuild
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

if ($SwiftOnly -and $KotlinOnly) {
    throw "Cannot pass both -SwiftOnly and -KotlinOnly."
}

$genSwift = -not $KotlinOnly
$genKotlin = -not $SwiftOnly

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
if ([string]::IsNullOrWhiteSpace($SwiftOut)) {
    $SwiftOut = Join-Path $repoRoot "mobile/ios/Generated"
}
if ([string]::IsNullOrWhiteSpace($KotlinOut)) {
    $KotlinOut = Join-Path $repoRoot "mobile/android/app/src/main/java"
}

$env:CARGO_INCREMENTAL = "0"

Push-Location $repoRoot
try {
    if (-not $SkipBuild) {
        $buildArgs = @("build", "--locked", "-p", "versyxdesk-mobile-core")
        if ($Profile -eq "release") {
            $buildArgs += "--release"
        }
        Write-Host "[uniffi] Building versyxdesk-mobile-core ($Profile)..." -ForegroundColor Cyan
        & cargo @buildArgs
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build failed with exit code $LASTEXITCODE"
        }
    }

    $targetDir = Join-Path $repoRoot "target/$Profile"
    $candidates = @(
        (Join-Path $targetDir "versyxdesk_mobile_core.dll"),
        (Join-Path $targetDir "libversyxdesk_mobile_core.dylib"),
        (Join-Path $targetDir "libversyxdesk_mobile_core.so")
    )
    $libPath = $candidates | Where-Object { Test-Path $_ } | Select-Object -First 1
    if (-not $libPath) {
        throw "Could not locate built versyxdesk_mobile_core shared library in $targetDir"
    }

    $summaryParts = [System.Collections.Generic.List[string]]::new()

    if ($genSwift) {
        # Clear stale generated files without touching unrelated Swift files.
        if (Test-Path $SwiftOut) {
            Get-ChildItem -Path $SwiftOut -Filter "versyxdesk_mobile_core*" -File -ErrorAction SilentlyContinue | Remove-Item -Force
        } else {
            New-Item -ItemType Directory -Path $SwiftOut -Force | Out-Null
        }

        Write-Host "[uniffi] Generating Swift bindings -> $SwiftOut" -ForegroundColor Cyan
        & cargo run --locked -p versyxdesk-mobile-core --features cli --bin uniffi-bindgen -- `
            generate --library $libPath --language swift --out-dir $SwiftOut
        if ($LASTEXITCODE -ne 0) {
            throw "uniffi-bindgen swift failed with exit code $LASTEXITCODE"
        }

        $swiftFile = Join-Path $SwiftOut "versyxdesk_mobile_core.swift"
        if (-not (Test-Path $swiftFile)) {
            throw "Expected Swift bindings file was not generated: $swiftFile"
        }
        $summaryParts.Add("Swift ($(Get-Item $swiftFile | ForEach-Object Length) bytes)")
    }

    if ($genKotlin) {
        $kotlinPkgDir = Join-Path $KotlinOut "uniffi/versyxdesk_mobile_core"
        if (Test-Path $kotlinPkgDir) {
            Remove-Item -Path $kotlinPkgDir -Recurse -Force
        }
        New-Item -ItemType Directory -Path $KotlinOut -Force | Out-Null

        Write-Host "[uniffi] Generating Kotlin bindings -> $KotlinOut" -ForegroundColor Cyan
        & cargo run --locked -p versyxdesk-mobile-core --features cli --bin uniffi-bindgen -- `
            generate --library $libPath --language kotlin --out-dir $KotlinOut
        if ($LASTEXITCODE -ne 0) {
            throw "uniffi-bindgen kotlin failed with exit code $LASTEXITCODE"
        }

        $kotlinFile = Join-Path $kotlinPkgDir "versyxdesk_mobile_core.kt"
        if (-not (Test-Path $kotlinFile)) {
            throw "Expected Kotlin bindings file was not generated: $kotlinFile"
        }
        $summaryParts.Add("Kotlin ($(Get-Item $kotlinFile | ForEach-Object Length) bytes)")
    }

    Write-Host "[uniffi] Generated $($summaryParts -join ' and ') bindings." -ForegroundColor Green
} finally {
    Pop-Location
}
