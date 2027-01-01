<#
.SYNOPSIS
    Audits VersyxDesk desktop & mobile dependency licenses for Apache-2.0 compatibility and
    generates or verifies THIRD_PARTY_LICENSES.txt and THIRD_PARTY_LICENSES_MOBILE.txt.

.PARAMETER Update
    Regenerates THIRD_PARTY_LICENSES.txt (desktop Windows EXEs) and THIRD_PARTY_LICENSES_MOBILE.txt
    (iOS & Android mobile clients + versyxdesk-mobile-core) from Cargo.lock and mobile manifests,
    then runs the full cross-platform compliance check.

.PARAMETER Check
    Verifies workspace license metadata, SPDX license compatibility across Windows desktop crates,
    multi-target mobile Rust SDK crates (Windows, iOS, Android), Swift manifests (Package.swift,
    project.yml, PrivacyInfo.xcprivacy, OFL.txt), Android Gradle manifests (libs.versions.toml,
    build.gradle.kts, OFL.txt), presence of mandatory legal files, and exact sync of both
    THIRD_PARTY_LICENSES.txt and THIRD_PARTY_LICENSES_MOBILE.txt. (Default when neither flag is set.)
#>
[CmdletBinding()]
param(
    [switch]$Update,
    [switch]$Check
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

if (-not $Update -and -not $Check) {
    $Check = $true
}

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$TargetTriple = 'x86_64-pc-windows-msvc'
$MobileTargetTriples = @('x86_64-pc-windows-msvc', 'aarch64-apple-ios', 'aarch64-linux-android')
$MobileShippingTriples = @('aarch64-apple-ios', 'aarch64-linux-android')
$WorkspacePackages = @('versyxdesk-core', 'versyxdesk-host', 'versyxdesk-app')
$MobileWorkspacePackages = @('versyxdesk-mobile-core')
$ExpectedWorkspaceLicense = 'Apache-2.0'

# Explicit allowlist for external SwiftPM package dependencies in mobile/ios/Package.swift.
# Intentionally empty: VersyxDesk iOS uses 100% Apple SDK frameworks + VersyxAtomics + versyxdesk-mobile-core.
$AllowedSwiftPackages = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)

# Explicit forbidden Android Gradle group prefixes (proprietary SDKs or non-Apache mobile services).
$ForbiddenAndroidGroupPrefixes = @(
    'com.google.mlkit',
    'com.google.android.gms',
    'com.google.firebase',
    'com.google.android.play',
    'com.huawei.hms'
)

# Explicit allowlist of Android Gradle plugins (all Apache-2.0).
$AllowedAndroidPlugins = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
foreach ($plug in @(
    'com.android.application',
    'com.android.library',
    'org.jetbrains.kotlin.android',
    'org.jetbrains.kotlin.plugin.compose',
    'org.jetbrains.kotlin.plugin.serialization'
)) {
    [void]$AllowedAndroidPlugins.Add($plug)
}

function Test-AndroidMavenCoord {
    param([string]$Coord)
    $clean = ($Coord -replace '@.*$', '').Trim()
    $parts = $clean -split ':'
    if ($parts.Length -lt 2) {
        return @{ Allowed = $false; Forbidden = $false; TestOnly = $false; License = ''; Reason = "Malformed Maven coordinate '$Coord'" }
    }
    $group = $parts[0]
    $artifact = $parts[1]
    $ga = "$group`:$artifact"

    foreach ($prefix in $ForbiddenAndroidGroupPrefixes) {
        if ($group -eq $prefix -or $group.StartsWith("$prefix.")) {
            return @{ Allowed = $false; Forbidden = $true; TestOnly = $false; License = ''; Reason = "Forbidden proprietary/Google-Play Android dependency '$ga' (matched '$prefix')" }
        }
    }

    if ($group -match '^androidx(\.[A-Za-z0-9_-]+)+$') {
        return @{ Allowed = $true; Forbidden = $false; TestOnly = $false; License = 'Apache-2.0'; Coord = $ga }
    }
    if ($group -eq 'org.jetbrains.kotlinx') {
        return @{ Allowed = $true; Forbidden = $false; TestOnly = $false; License = 'Apache-2.0'; Coord = $ga }
    }
    if ($ga -eq 'com.google.zxing:core') {
        return @{ Allowed = $true; Forbidden = $false; TestOnly = $false; License = 'Apache-2.0'; Coord = $ga }
    }
    if ($ga -eq 'com.google.oboe:oboe') {
        return @{ Allowed = $true; Forbidden = $false; TestOnly = $false; License = 'Apache-2.0'; Coord = $ga }
    }
    if ($ga -eq 'net.java.dev.jna:jna') {
        return @{ Allowed = $true; Forbidden = $false; TestOnly = $false; License = 'Apache-2.0 (dual Apache-2.0 OR LGPL-2.1-or-later; used under Apache-2.0)'; Coord = $ga }
    }
    if ($ga -eq 'org.robolectric:robolectric') {
        return @{ Allowed = $true; Forbidden = $false; TestOnly = $true; License = 'MIT (test-only)'; Coord = $ga }
    }
    if ($ga -eq 'junit:junit') {
        return @{ Allowed = $true; Forbidden = $false; TestOnly = $true; License = 'EPL-1.0 (test-only)'; Coord = $ga }
    }

    return @{ Allowed = $false; Forbidden = $false; TestOnly = $false; License = ''; Reason = "Unapproved Android Gradle dependency '$ga'. Verify Apache-2.0/MIT/BSD compatibility and add to Test-AndroidMavenCoord in scripts/audit-licenses.ps1." }
}

# Explicit allowlist of SPDX license IDs compatible with VersyxDesk's Apache-2.0 license.
# Any crate whose SPDX expression cannot be satisfied purely using this set fails the audit.
$AllowedSpdxIds = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
foreach ($id in @(
    'Apache-2.0',
    'Apache-2.0 WITH LLVM-exception',
    'MIT',
    'MIT-0',
    'BSD-2-Clause',
    'BSD-3-Clause',
    'ISC',
    'Unicode-3.0',
    'MPL-2.0',
    'BSL-1.0',
    'Zlib',
    '0BSD',
    'CC0-1.0',
    'Unlicense'
)) {
    [void]$AllowedSpdxIds.Add($id)
}

# Documented weak-copyleft (MPL-2.0) crates whose Section 3.2 source-availability notice is included in
# NOTICE and THIRD_PARTY_LICENSES.txt. Adding any new MPL-2.0 crate intentionally fails until documented.
$DocumentedMpl2Crates = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
[void]$DocumentedMpl2Crates.Add('option-ext')

# Documented weak-copyleft (MPL-2.0) crates allowed specifically in versyxdesk-mobile-core (documented
# in root NOTICE Section 8 under MPL-2.0 Section 3.2/3.3; not linked into desktop Windows EXEs).
$DocumentedMobileMpl2Crates = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
foreach ($mc in @(
    'option-ext',
    'uniffi',
    'uniffi_core',
    'uniffi_internal_macros',
    'uniffi_macros',
    'uniffi_meta',
    'uniffi_pipeline',
    'uniffi_bindgen',
    'uniffi_udl'
)) {
    [void]$DocumentedMobileMpl2Crates.Add($mc)
}

# Desktop-only or non-pure-Rust crates that must NEVER leak into versyxdesk-mobile-core normal deps.
$ForbiddenMobileNormalCrates = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
foreach ($fc in @(
    'reqwest',
    'axum',
    'aws-lc-rs',
    'aws-lc-sys',
    'openssl-sys',
    'rustls-platform-verifier',
    'rustls-platform-verifier-android'
)) {
    [void]$ForbiddenMobileNormalCrates.Add($fc)
}

# Crates whose upstream NOTICE files are already verbatim-included in THIRD_PARTY_LICENSES.txt.
$DocumentedUpstreamNoticeCrates = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
[void]$DocumentedUpstreamNoticeCrates.Add('rusty-opus')

function Tokenize-Spdx {
    param([string]$Expr)
    # Normalize legacy Cargo '/' separator to ' OR '
    $norm = $Expr -replace '\s*/\s*', ' OR '
    $tokens = [System.Collections.Generic.List[string]]::new()
    $i = 0
    while ($i -lt $norm.Length) {
        $ch = $norm[$i]
        if ([char]::IsWhiteSpace($ch)) {
            $i++
            continue
        }
        if ($ch -eq '(' -or $ch -eq ')') {
            $tokens.Add($ch.ToString())
            $i++
            continue
        }
        $start = $i
        while ($i -lt $norm.Length -and -not [char]::IsWhiteSpace($norm[$i]) -and $norm[$i] -ne '(' -and $norm[$i] -ne ')') {
            $i++
        }
        $tokens.Add($norm.Substring($start, $i - $start))
    }
    # Merge "X WITH Y" into a single compound license token (case-sensitive SPDX operator)
    $merged = [System.Collections.Generic.List[string]]::new()
    for ($j = 0; $j -lt $tokens.Count; $j++) {
        if ($j + 2 -lt $tokens.Count -and $tokens[$j + 1] -ceq 'WITH') {
            $merged.Add("$($tokens[$j]) WITH $($tokens[$j + 2])")
            $j += 2
        } else {
            $merged.Add($tokens[$j])
        }
    }
    return ,$merged
}

function Evaluate-Spdx {
    param([string]$Expr)
    if ([string]::IsNullOrWhiteSpace($Expr)) {
        return @{ Ok = $false; Disallowed = @('<MISSING>'); RequiresMpl = $false }
    }
    $tokens = Tokenize-Spdx -Expr $Expr
    $state = @{
        Pos = 0
        SyntaxError = $false
        SyntaxErrors = [System.Collections.Generic.List[string]]::new()
    }

    function Record-SyntaxError {
        param([string]$Tag)
        $state.SyntaxError = $true
        $state.SyntaxErrors.Add($Tag)
        return @{ Ok = $false; Disallowed = @($Tag); RequiresMpl = $false }
    }

    function Parse-Or {
        $left = Parse-And
        while ($state.Pos -lt $tokens.Count -and $tokens[$state.Pos] -ceq 'OR') {
            $state.Pos++
            $right = Parse-And
            if ($left.Ok -and $right.Ok) {
                $left = @{
                    Ok = $true
                    Disallowed = @()
                    RequiresMpl = ($left.RequiresMpl -and $right.RequiresMpl)
                }
            } elseif ($left.Ok) {
                # Keep left
            } elseif ($right.Ok) {
                $left = $right
            } else {
                $left = @{
                    Ok = $false
                    Disallowed = @($left.Disallowed + $right.Disallowed | Select-Object -Unique)
                    RequiresMpl = ($left.RequiresMpl -or $right.RequiresMpl)
                }
            }
        }
        return $left
    }

    function Parse-And {
        $left = Parse-Atom
        while ($state.Pos -lt $tokens.Count -and $tokens[$state.Pos] -ceq 'AND') {
            $state.Pos++
            $right = Parse-Atom
            $left = @{
                Ok = ($left.Ok -and $right.Ok)
                Disallowed = @($left.Disallowed + $right.Disallowed | Select-Object -Unique)
                RequiresMpl = ($left.RequiresMpl -or $right.RequiresMpl)
            }
        }
        return $left
    }

    function Parse-Atom {
        if ($state.Pos -ge $tokens.Count) {
            return (Record-SyntaxError -Tag '<UNEXPECTED_END>')
        }
        $tok = $tokens[$state.Pos]
        if ($tok -eq '(') {
            $state.Pos++
            $inner = Parse-Or
            if ($state.Pos -ge $tokens.Count -or $tokens[$state.Pos] -ne ')') {
                [void](Record-SyntaxError -Tag '<UNCLOSED_PAREN>')
                return @{
                    Ok = $false
                    Disallowed = @($inner.Disallowed + '<UNCLOSED_PAREN>' | Select-Object -Unique)
                    RequiresMpl = $inner.RequiresMpl
                }
            }
            $state.Pos++
            return $inner
        }
        if ($tok -eq ')' -or $tok -ceq 'OR' -or $tok -ceq 'AND' -or $tok -ceq 'WITH') {
            return (Record-SyntaxError -Tag "<UNEXPECTED_TOKEN:$tok>")
        }
        $state.Pos++
        $ok = $AllowedSpdxIds.Contains($tok)
        return @{
            Ok = $ok
            Disallowed = if ($ok) { @() } else { @($tok) }
            RequiresMpl = ($tok -ceq 'MPL-2.0')
        }
    }

    $res = Parse-Or
    if ($state.SyntaxError -or $state.Pos -ne $tokens.Count) {
        $errs = [System.Collections.Generic.List[string]]::new()
        foreach ($se in $state.SyntaxErrors) { $errs.Add($se) }
        if ($state.Pos -ne $tokens.Count) {
            $errs.Add("<PARSE_ERROR:$Expr>")
        }
        return @{
            Ok = $false
            Disallowed = @($errs | Select-Object -Unique)
            RequiresMpl = $false
        }
    }
    return $res
}

function Get-CargoTreeCrates {
    param(
        [string]$Package,
        [string]$Edges,
        [string]$Target = $TargetTriple,
        [string[]]$ExtraArgs = @()
    )
    $treeArgs = @('tree', '--locked', '-p', $Package, '--target', $Target, '--edges', $Edges, '--prefix', 'none', '--format', '{p}') + $ExtraArgs
    $raw = & cargo @treeArgs 2>&1
    if ($LASTEXITCODE -ne 0) {
        throw "cargo tree failed for $Package ($Target, $Edges): $($raw -join "`n")"
    }
    $set = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
    foreach ($line in $raw) {
        $trimmed = "$line".Trim()
        if ([string]::IsNullOrWhiteSpace($trimmed)) { continue }
        $parts = $trimmed -split '\s+'
        if ($parts.Length -ge 2 -and $parts[1].StartsWith('v')) {
            [void]$set.Add("$($parts[0])|$($parts[1].Substring(1))")
        }
    }
    return ,$set
}

function Normalize-Lf {
    param([string]$Text)
    return ($Text -replace "`r`n", "`n" -replace "`r", "`n").TrimEnd("`n")
}

function Extract-CrateCopyrights {
    param(
        [psobject]$Pkg
    )
    $manifestDir = Split-Path -Parent $Pkg.manifest_path
    $lines = [System.Collections.Generic.List[string]]::new()
    $seen = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)

    if (Test-Path $manifestDir) {
        $licFiles = Get-ChildItem -Path $manifestDir -File -ErrorAction SilentlyContinue |
            Where-Object { $_.Name -match '^(?i)(LICENSE|LICENCE|COPYRIGHT|COPYING)' } |
            Sort-Object Name
        foreach ($lf in $licFiles) {
            $content = Get-Content -Path $lf.FullName -Raw -Encoding utf8 -ErrorAction SilentlyContinue
            if ([string]::IsNullOrWhiteSpace($content)) { continue }
            foreach ($rawLine in ($content -split "`r?`n")) {
                $t = $rawLine.Trim()
                $t = $t -replace '^//\s*', ''
                $t = $t -replace '^#\s*', ''
                $t = $t -replace '^\*\s*', ''
                $t = $t.Trim()
                if (($t -cmatch '^Copyright\b' -or $t.Contains([char]0x00A9)) -and
                    $t -notmatch '(?i)^copyright\s+(notice|license|holder|owners?|and\s+permission|law|statement)\b' -and
                    $t -notmatch '\[yyyy\]' -and
                    $t -notmatch '\[name of copyright owner\]' -and
                    $t -notmatch '(?i)^COPYRIGHT AND PERMISSION') {
                    if ($t.Length -gt 180) { continue }
                    if ($seen.Add($t)) {
                        $lines.Add($t)
                    }
                }
            }
        }
    }

    if ($lines.Count -eq 0) {
        if ($Pkg.authors -and $Pkg.authors.Count -gt 0) {
            $authorStr = ($Pkg.authors -join ', ')
            $lines.Add("Authors: $authorStr")
        } elseif (-not [string]::IsNullOrWhiteSpace($Pkg.repository)) {
            $lines.Add("Contributors ($($Pkg.repository))")
        } else {
            $lines.Add("Contributors to $($Pkg.name)")
        }
    }
    return ,$lines
}

Push-Location $RepoRoot
try {
    Write-Host "Running VersyxDesk license audit (desktop: $TargetTriple; mobile: $($MobileTargetTriples -join ', '))..."

    $metaJson = & cargo metadata --locked --format-version 1 --all-features
    if ($LASTEXITCODE -ne 0) {
        throw "cargo metadata failed (exit code $LASTEXITCODE)"
    }
    $meta = $metaJson | ConvertFrom-Json

    $pkgMap = @{}
    $wsSet = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
    foreach ($wm in $meta.workspace_members) {
        [void]$wsSet.Add($wm)
    }

    $errors = [System.Collections.Generic.List[string]]::new()

    # 1. Verify workspace package license metadata
    foreach ($p in $meta.packages) {
        $key = "$($p.name)|$($p.version)"
        $pkgMap[$key] = $p
        if ($wsSet.Contains($p.id)) {
            if ($p.license -ne $ExpectedWorkspaceLicense) {
                $errors.Add("Workspace crate '$($p.name)' has license='$($p.license)'; expected '$ExpectedWorkspaceLicense' (set license.workspace = true).")
            }
        }
    }

    # 2. Compute exact compiled normal & build dependency sets
    $normalKeys = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
    $allKeys = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
    foreach ($wsPkg in $WorkspacePackages) {
        foreach ($k in (Get-CargoTreeCrates -Package $wsPkg -Edges 'normal')) {
            [void]$normalKeys.Add($k)
            [void]$allKeys.Add($k)
        }
        foreach ($k in (Get-CargoTreeCrates -Package $wsPkg -Edges 'normal,build')) {
            [void]$allKeys.Add($k)
        }
    }

    $normalCrates = [System.Collections.Generic.List[psobject]]::new()
    $buildOnlyCrates = [System.Collections.Generic.List[psobject]]::new()

    foreach ($k in ($allKeys | Sort-Object)) {
        $p = $pkgMap[$k]
        if ($null -eq $p) {
            $errors.Add("Resolved crate '$k' missing from cargo metadata.")
            continue
        }
        if ($wsSet.Contains($p.id)) { continue }

        $eval = Evaluate-Spdx -Expr $p.license
        if (-not $eval.Ok) {
            $errors.Add("Disallowed or missing license on $($p.name) $($p.version): '$($p.license)' (disallowed: $($eval.Disallowed -join ', '))")
        }
        if ($eval.RequiresMpl -and -not $DocumentedMpl2Crates.Contains($p.name)) {
            $errors.Add("Undocumented MPL-2.0 dependency '$($p.name) $($p.version)'. Add Section 3.2 source-availability notice to NOTICE and THIRD_PARTY_LICENSES.txt before approving.")
        }

        if ($normalKeys.Contains($k)) {
            $normalCrates.Add($p)
            $mdir = Split-Path -Parent $p.manifest_path
            if ((Test-Path $mdir) -and -not $DocumentedUpstreamNoticeCrates.Contains($p.name)) {
                $noticeFile = Get-ChildItem -Path $mdir -File -ErrorAction SilentlyContinue |
                    Where-Object { $_.Name -match '^(?i)NOTICE(\.(txt|md))?$' } |
                    Select-Object -First 1
                if ($null -ne $noticeFile) {
                    $errors.Add("Undocumented upstream NOTICE file in '$($p.name) $($p.version)' ($($noticeFile.Name)). Reproduce its attribution notice in THIRD_PARTY_LICENSES.txt and add '$($p.name)' to `$DocumentedUpstreamNoticeCrates.")
                }
            }
        } else {
            $buildOnlyCrates.Add($p)
        }
    }

    $normalCrates = @($normalCrates | Sort-Object { $_.name.ToLowerInvariant() }, version)
    $buildOnlyCrates = @($buildOnlyCrates | Sort-Object { $_.name.ToLowerInvariant() }, version)

    Write-Host "Checked $($normalCrates.Count) active compiled crates + $($buildOnlyCrates.Count) build-only crates."

    # 2b. Audit cross-platform mobile SDK crates across Windows, iOS, and Android targets (+ --features cli on host)
    # Use `normal,no-proc-macro` for shipping target-linked normal crates so host-compiled proc-macro
    # subtrees (e.g. `uniffi_macros -> tempfile -> windows-sys` on Windows) never leak host-OS crates
    # into cross-platform `THIRD_PARTY_LICENSES_MOBILE.txt` verification on Linux/macOS CI.
    # `$mobileAllKeys` still pulls full `normal,build` (+ `--features cli`) for complete SPDX/MPL auditing.
    $mobileNormalKeys = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
    $mobileShippingNormalKeys = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
    $mobileAllKeys = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
    foreach ($mobPkg in $MobileWorkspacePackages) {
        foreach ($mobTarget in $MobileTargetTriples) {
            $isShipping = $MobileShippingTriples -contains $mobTarget
            foreach ($k in (Get-CargoTreeCrates -Package $mobPkg -Target $mobTarget -Edges 'normal,no-proc-macro')) {
                [void]$mobileNormalKeys.Add($k)
                [void]$mobileAllKeys.Add($k)
                if ($isShipping) {
                    [void]$mobileShippingNormalKeys.Add($k)
                }
            }
            foreach ($k in (Get-CargoTreeCrates -Package $mobPkg -Target $mobTarget -Edges 'normal,build')) {
                [void]$mobileAllKeys.Add($k)
            }
        }
        foreach ($k in (Get-CargoTreeCrates -Package $mobPkg -Target $TargetTriple -Edges 'normal,build' -ExtraArgs @('--features', 'cli'))) {
            [void]$mobileAllKeys.Add($k)
        }
    }

    $mobileAuditedCount = 0
    $uniffiPkg = $null
    $mobileShippingNormalCrates = [System.Collections.Generic.List[psobject]]::new()
    foreach ($k in ($mobileAllKeys | Sort-Object)) {
        $p = $pkgMap[$k]
        if ($null -eq $p) {
            $errors.Add("Resolved mobile crate '$k' missing from cargo metadata.")
            continue
        }
        if ($wsSet.Contains($p.id)) { continue }
        $mobileAuditedCount++
        if ($p.name -eq 'uniffi') { $uniffiPkg = $p }
        if ($mobileShippingNormalKeys.Contains($k)) {
            $mobileShippingNormalCrates.Add($p)
        }

        if ($mobileNormalKeys.Contains($k) -and $ForbiddenMobileNormalCrates.Contains($p.name)) {
            $errors.Add("Forbidden desktop/native-TLS dependency '$($p.name) $($p.version)' leaked into versyxdesk-mobile-core normal dependencies.")
        }

        $eval = Evaluate-Spdx -Expr $p.license
        if (-not $eval.Ok) {
            $errors.Add("Disallowed or missing license on mobile crate $($p.name) $($p.version): '$($p.license)' (disallowed: $($eval.Disallowed -join ', '))")
        }
        if ($eval.RequiresMpl -and -not $DocumentedMobileMpl2Crates.Contains($p.name)) {
            $errors.Add("Undocumented MPL-2.0 mobile dependency '$($p.name) $($p.version)'. Document in NOTICE and `$DocumentedMobileMpl2Crates before approving.")
        }
        if ($mobileNormalKeys.Contains($k)) {
            $mdir = Split-Path -Parent $p.manifest_path
            if ((Test-Path $mdir) -and -not $DocumentedUpstreamNoticeCrates.Contains($p.name)) {
                $noticeFile = Get-ChildItem -Path $mdir -File -ErrorAction SilentlyContinue |
                    Where-Object { $_.Name -match '^(?i)NOTICE(\.(txt|md))?$' } |
                    Select-Object -First 1
                if ($null -ne $noticeFile) {
                    $errors.Add("Undocumented upstream NOTICE file in mobile crate '$($p.name) $($p.version)' ($($noticeFile.Name)).")
                }
            }
        }
    }
    $mobileShippingNormalCrates = @($mobileShippingNormalCrates | Sort-Object { $_.name.ToLowerInvariant() }, version)
    Write-Host "Checked $mobileAuditedCount unique mobile SDK crates across $($MobileTargetTriples -join ', ') (+ cli); $($mobileShippingNormalCrates.Count) shipping iOS/Android normal crates."

    # 2c. Static audit of iOS SwiftPM & XcodeGen dependency graph + PrivacyInfo + Geist OFL parity
    $iosPackagePath = Join-Path $RepoRoot 'mobile/ios/Package.swift'
    $iosProjectPath = Join-Path $RepoRoot 'mobile/ios/project.yml'
    $iosOflPath = Join-Path $RepoRoot 'mobile/ios/App/Resources/Fonts/OFL.txt'
    $iosPrivacyPaths = @(
        'mobile/ios/App/PrivacyInfo.xcprivacy',
        'mobile/ios/ShareExtension/PrivacyInfo.xcprivacy'
    )
    $desktopOflPath = Join-Path $RepoRoot 'crates/versyxdesk-app/assets/fonts/OFL.txt'

    foreach ($iosReq in @(
        'mobile/ios/Package.swift',
        'mobile/ios/project.yml',
        'mobile/ios/App/Resources/Fonts/OFL.txt',
        'mobile/ios/App/PrivacyInfo.xcprivacy',
        'mobile/ios/ShareExtension/PrivacyInfo.xcprivacy'
    )) {
        if (-not (Test-Path (Join-Path $RepoRoot $iosReq))) {
            $errors.Add("Missing required iOS compliance file: $iosReq")
        }
    }

    if (Test-Path $iosPackagePath) {
        $swiftRaw = Get-Content -Path $iosPackagePath -Raw -Encoding utf8
        $swiftNoComments = [regex]::Replace($swiftRaw, '/\*[\s\S]*?\*/', '')
        $swiftNoComments = [regex]::Replace($swiftNoComments, '//[^\r\n]*', '')
        $pkgMatches = [regex]::Matches($swiftNoComments, '\.package\s*\(([^)]*)\)')
        foreach ($m in $pkgMatches) {
            $spec = ($m.Groups[1].Value -replace '\s+', ' ').Trim()
            if (-not $AllowedSwiftPackages.Contains($spec)) {
                $errors.Add("Unapproved third-party SwiftPM dependency in mobile/ios/Package.swift: '.package($spec)'. Verify Apache-2.0/MIT/BSD compatibility and register in `$AllowedSwiftPackages.")
            }
        }
    }

    if (Test-Path $iosProjectPath) {
        $projRaw = Get-Content -Path $iosProjectPath -Raw -Encoding utf8
        if ($projRaw -match '(?m)^packages\s*:') {
            $errors.Add("Unapproved top-level 'packages:' block in mobile/ios/project.yml. Verify Apache-2.0/MIT/BSD license and update scripts/audit-licenses.ps1.")
        }
        foreach ($line in ($projRaw -split "`r?`n")) {
            $trimmed = $line.Trim()
            if ($trimmed.StartsWith('#')) { continue }
            if ($trimmed -match '^-\s*package\s*:\s*(.+)$') {
                $errors.Add("Unapproved Swift package target dependency in mobile/ios/project.yml: '$($Matches[1].Trim())'")
            }
            if ($trimmed -match '^-\s*framework\s*:\s*(.+)$') {
                $fw = $Matches[1].Trim().Trim('"', "'")
                if ($fw -ne 'Frameworks/VersyxDeskMobileCore.xcframework') {
                    $errors.Add("Unapproved third-party iOS framework in mobile/ios/project.yml: '$fw'")
                }
            }
        }
    }

    if ((Test-Path $desktopOflPath) -and (Test-Path $iosOflPath)) {
        $deskOflNorm = Normalize-Lf (Get-Content -Path $desktopOflPath -Raw -Encoding utf8)
        $iosOflNorm = Normalize-Lf (Get-Content -Path $iosOflPath -Raw -Encoding utf8)
        if ($deskOflNorm -cne $iosOflNorm) {
            $errors.Add('mobile/ios/App/Resources/Fonts/OFL.txt differs from crates/versyxdesk-app/assets/fonts/OFL.txt; keep verbatim identical.')
        }
    }

    foreach ($privRel in $iosPrivacyPaths) {
        $privFull = Join-Path $RepoRoot $privRel
        if (Test-Path $privFull) {
            $privText = Get-Content -Path $privFull -Raw -Encoding utf8
            if ($privText -notmatch '<key>NSPrivacyTracking</key>\s*<false\s*/>') {
                $errors.Add("$privRel must declare <key>NSPrivacyTracking</key><false/>.")
            }
        }
    }
    Write-Host 'Checked iOS SwiftPM/XcodeGen dependency graph, App & ShareExtension PrivacyInfo.xcprivacy, and Geist OFL.txt.'

    # 2d. Static audit of Android Gradle dependency graph + Geist OFL parity
    $gradleTomlPath = Join-Path $RepoRoot 'mobile/android/gradle/libs.versions.toml'
    $gradleAppBuildPath = Join-Path $RepoRoot 'mobile/android/app/build.gradle.kts'
    $gradleRootBuildPath = Join-Path $RepoRoot 'mobile/android/build.gradle.kts'
    $gradleSettingsPath = Join-Path $RepoRoot 'mobile/android/settings.gradle.kts'
    $androidOflPath = Join-Path $RepoRoot 'mobile/android/app/src/main/assets/licenses/OFL.txt'

    foreach ($andReq in @(
        'mobile/android/gradle/libs.versions.toml',
        'mobile/android/app/build.gradle.kts',
        'mobile/android/build.gradle.kts',
        'mobile/android/settings.gradle.kts',
        'mobile/android/app/src/main/assets/licenses/OFL.txt'
    )) {
        if (-not (Test-Path (Join-Path $RepoRoot $andReq))) {
            $errors.Add("Missing required Android compliance file: $andReq")
        }
    }

    if ((Test-Path $desktopOflPath) -and (Test-Path $androidOflPath)) {
        $deskOflNorm = Normalize-Lf (Get-Content -Path $desktopOflPath -Raw -Encoding utf8)
        $andOflNorm = Normalize-Lf (Get-Content -Path $androidOflPath -Raw -Encoding utf8)
        if ($deskOflNorm -cne $andOflNorm) {
            $errors.Add('mobile/android/app/src/main/assets/licenses/OFL.txt differs from crates/versyxdesk-app/assets/fonts/OFL.txt; keep verbatim identical.')
        }
    }

    $gradleLibCatalog = @{}
    $gradlePluginCatalog = @{}
    $gradleAuditedCount = 0
    $androidRuntimeMap = @{}

    if (Test-Path $gradleTomlPath) {
        $section = ''
        foreach ($rawLine in (Get-Content -Path $gradleTomlPath -Encoding utf8)) {
            $line = ($rawLine -replace '#.*$', '').Trim()
            if ([string]::IsNullOrWhiteSpace($line)) { continue }
            if ($line -match '^\[([A-Za-z0-9_-]+)\]$') {
                $section = $Matches[1]
                continue
            }
            if ($section -eq 'libraries' -and $line -match '^([A-Za-z0-9_-]+)\s*=\s*\{(.+)\}$') {
                $alias = $Matches[1]
                $body = $Matches[2]
                $coord = $null
                if ($body -match 'module\s*=\s*"([^"]+)"') {
                    $coord = $Matches[1]
                } elseif ($body -match 'group\s*=\s*"([^"]+)"' -and $body -match 'name\s*=\s*"([^"]+)"') {
                    $g = [regex]::Match($body, 'group\s*=\s*"([^"]+)"').Groups[1].Value
                    $n = [regex]::Match($body, 'name\s*=\s*"([^"]+)"').Groups[1].Value
                    $coord = "$g`:$n"
                }
                if ([string]::IsNullOrWhiteSpace($coord)) {
                    $errors.Add("Could not parse Gradle library alias '$alias' in mobile/android/gradle/libs.versions.toml.")
                    continue
                }
                $coordCheck = Test-AndroidMavenCoord -Coord $coord
                $gradleAuditedCount++
                if (-not $coordCheck.Allowed) {
                    $errors.Add("Android catalog ($alias): $($coordCheck.Reason)")
                } else {
                    $gradleLibCatalog[$alias] = $coordCheck
                }
            } elseif ($section -eq 'plugins' -and $line -match '^([A-Za-z0-9_-]+)\s*=\s*\{(.+)\}$') {
                $alias = $Matches[1]
                $body = $Matches[2]
                if ($body -match 'id\s*=\s*"([^"]+)"') {
                    $pluginId = $Matches[1]
                    $gradlePluginCatalog[$alias] = $pluginId
                    $gradleAuditedCount++
                    if (-not $AllowedAndroidPlugins.Contains($pluginId)) {
                        $errors.Add("Unapproved Android Gradle plugin '$pluginId' ($alias) in mobile/android/gradle/libs.versions.toml.")
                    }
                }
            }
        }
    }

    if (Test-Path $gradleAppBuildPath) {
        $appBuildText = Get-Content -Path $gradleAppBuildPath -Raw -Encoding utf8
        if ($appBuildText -notmatch 'LGPL2\.1') {
            $errors.Add('mobile/android/app/build.gradle.kts must exclude /META-INF/LGPL2.1 when shipping JNA strictly under Apache-2.0.')
        }

        $depLines = $appBuildText -split "`r?`n"
        foreach ($rawLine in $depLines) {
            $line = ($rawLine -replace '//.*$', '').Trim()
            if ([string]::IsNullOrWhiteSpace($line)) { continue }
            if ($line -match '^(implementation|api|runtimeOnly|compileOnly|releaseImplementation|debugImplementation|testImplementation|androidTestImplementation|kapt|ksp)\s*\(') {
                $cfg = $Matches[1]
                $openIdx = $line.IndexOf('(')
                $depth = 0
                $inQuotes = $false
                $closeIdx = -1
                for ($ci = $openIdx; $ci -lt $line.Length; $ci++) {
                    $ch = $line[$ci]
                    if ($ch -eq '"' -and ($ci -eq 0 -or $line[$ci - 1] -ne '\')) {
                        $inQuotes = -not $inQuotes
                        continue
                    }
                    if ($inQuotes) { continue }
                    if ($ch -eq '(') {
                        $depth++
                    } elseif ($ch -eq ')') {
                        $depth--
                        if ($depth -eq 0) {
                            $closeIdx = $ci
                            break
                        }
                    }
                }
                if ($closeIdx -le $openIdx) { continue }
                $expr = $line.Substring($openIdx + 1, $closeIdx - $openIdx - 1).Trim()
                $isRuntimeCfg = $cfg -in @('implementation', 'api', 'runtimeOnly', 'compileOnly', 'releaseImplementation')
                $isTestCfg = $cfg -in @('testImplementation', 'androidTestImplementation')

                # Unwrap platform(...)
                $inner = $expr
                if ($inner -match '^platform\s*\((.+)\)$') {
                    $inner = $Matches[1].Trim()
                }

                if ($inner -match '^libs\.([A-Za-z0-9_.]+)$') {
                    $alias = ($Matches[1] -replace '\.', '-')
                    if (-not $gradleLibCatalog.ContainsKey($alias)) {
                        $errors.Add("mobile/android/app/build.gradle.kts references unknown catalog alias 'libs.$($Matches[1])' ($alias).")
                        continue
                    }
                    $info = $gradleLibCatalog[$alias]
                    if ($info.TestOnly -and -not $isTestCfg) {
                        $errors.Add("Test-only Android dependency '$($info.Coord)' ($($info.License)) must NEVER be declared in '$cfg' (use testImplementation/androidTestImplementation only).")
                    }
                    if ($isRuntimeCfg) {
                        $androidRuntimeMap[$info.Coord] = $info.License
                    }
                } elseif ($inner -match '^"([^"]+)"$') {
                    $rawCoord = $Matches[1]
                    $coordCheck = Test-AndroidMavenCoord -Coord $rawCoord
                    $gradleAuditedCount++
                    if (-not $coordCheck.Allowed) {
                        $errors.Add("mobile/android/app/build.gradle.kts ($cfg): $($coordCheck.Reason)")
                    } else {
                        if ($coordCheck.TestOnly -and -not $isTestCfg) {
                            $errors.Add("Test-only inline Android dependency '$($coordCheck.Coord)' must NEVER be declared in '$cfg'.")
                        }
                        if ($isRuntimeCfg) {
                            $androidRuntimeMap[$coordCheck.Coord] = $coordCheck.License
                        }
                    }
                }
            }
        }
    }

    # Raw inline Maven coordinate scan across all Gradle build/settings scripts so multi-line calls
    # or trailing closure blocks can never slip past Test-AndroidMavenCoord.
    foreach ($extraGradle in @($gradleAppBuildPath, $gradleRootBuildPath, $gradleSettingsPath)) {
        if (-not (Test-Path $extraGradle)) { continue }
        $extraText = Get-Content -Path $extraGradle -Raw -Encoding utf8
        foreach ($m in [regex]::Matches($extraText, '"([a-z][a-z0-9._-]+:[a-z][a-z0-9._-]+:[^"]+)"')) {
            $coordCheck = Test-AndroidMavenCoord -Coord $m.Groups[1].Value
            if (-not $coordCheck.Allowed) {
                $errors.Add("${extraGradle}: $($coordCheck.Reason)")
            }
        }
    }

    $androidRuntimeEntries = @($androidRuntimeMap.Keys | Sort-Object | ForEach-Object { "$_ | $($androidRuntimeMap[$_])" })
    Write-Host "Checked $gradleAuditedCount Android Gradle library/plugin declarations ($($androidRuntimeEntries.Count) shipped runtime libraries) and Geist OFL.txt."

    if ($Update) {
        Write-Host "Generating THIRD_PARTY_LICENSES.txt..."
        $sb = [System.Text.StringBuilder]::new(131072)

        $appendLine = {
            param([string]$s = '')
            [void]$sb.Append($s).Append("`n")
        }
        $appendSep = {
            param([string]$title)
            & $appendLine ''
            & $appendLine ('=' * 80)
            & $appendLine $title
            & $appendLine ('=' * 80)
            & $appendLine ''
        }

        & $appendLine 'VersyxDesk -- Third-Party Open Source Licenses & Attribution Notices'
        & $appendLine '================================================================================'
        & $appendLine ''
        & $appendLine 'VersyxDesk is Copyright 2026 Versyx Digital and licensed under the'
        & $appendLine 'Apache License, Version 2.0 (see the root LICENSE file).'
        & $appendLine ''
        & $appendLine 'This file contains the required third-party copyright notices, attribution'
        & $appendLine 'notices, source-code availability notices, and license texts for bundled'
        & $appendLine 'fonts, icons, and compiled Rust dependencies shipped in VersyxDesk.exe,'
        & $appendLine 'VersyxDesk-Host.exe, and VersyxDesk-Server.exe.'
        & $appendLine ''
        & $appendLine 'Regenerate or verify with: pwsh -File scripts/audit-licenses.ps1 -Check'

        # Section 1: Bundled Fonts (OFL-1.1)
        & $appendSep '1. BUNDLED FONTS -- GEIST & GEIST MONO (SIL OPEN FONT LICENSE 1.1)'
        & $appendLine 'Bundled unmodified in VersyxDesk.exe and VersyxDesk-Host.exe:'
        & $appendLine '  - Geist (Regular, Medium, SemiBold, Bold -- v1.800)'
        & $appendLine '  - Geist Mono (Regular, Medium, SemiBold -- v1.701)'
        & $appendLine 'Source: https://github.com/vercel/geist-font'
        & $appendLine ''
        $oflPath = Join-Path $RepoRoot 'crates/versyxdesk-app/assets/fonts/OFL.txt'
        if (-not (Test-Path $oflPath)) { throw "Missing $oflPath" }
        & $appendLine (Normalize-Lf (Get-Content -Path $oflPath -Raw -Encoding utf8))

        # Section 2: Bundled Icons (Lucide ISC + Feather MIT)
        & $appendSep '2. BUNDLED ICONS -- LUCIDE ICONS (ISC) & FEATHER-DERIVED ICONS (MIT)'
        & $appendLine 'Bundled in VersyxDesk.exe, VersyxDesk-Host.exe, and gpui-kit-assets.'
        & $appendLine 'Source: https://lucide.dev / https://github.com/lucide-icons/lucide'
        & $appendLine ''
        $lucidePath = Join-Path $RepoRoot 'crates/versyxdesk-app/assets/icons/LICENSE-LUCIDE.txt'
        if (-not (Test-Path $lucidePath)) { throw "Missing $lucidePath" }
        & $appendLine (Normalize-Lf (Get-Content -Path $lucidePath -Raw -Encoding utf8))

        # Section 3: Weak File-Level Copyleft (MPL-2.0)
        $optExt = $normalCrates | Where-Object { $_.name -eq 'option-ext' } | Select-Object -First 1
        if ($null -eq $optExt) {
            throw "Expected option-ext in active normal crates; update script if removed."
        }
        & $appendSep "3. WEAK COPYLEFT COMPONENT -- option-ext $($optExt.version) (MOZILLA PUBLIC LICENSE 2.0)"
        & $appendLine "Component: option-ext $($optExt.version) (transitive dependency of dirs -> dirs-sys)"
        & $appendLine 'License:   Mozilla Public License Version 2.0 (MPL-2.0)'
        & $appendLine 'Status:    Unmodified Covered Software combined into an Apache-2.0 Larger Work'
        & $appendLine '           pursuant to MPL-2.0 Section 3.3.'
        & $appendLine ''
        & $appendLine 'Source Code Availability (MPL-2.0 Section 3.2):'
        & $appendLine "  The unmodified Source Code Form of option-ext $($optExt.version) is available under the"
        & $appendLine '  terms of the Mozilla Public License, Version 2.0 at:'
        & $appendLine '    - https://github.com/soc/option-ext'
        & $appendLine "    - https://crates.io/crates/option-ext/$($optExt.version)"
        & $appendLine ''
        $optExtLic = Join-Path (Split-Path -Parent $optExt.manifest_path) 'LICENSE.txt'
        if (-not (Test-Path $optExtLic)) { throw "Missing $optExtLic" }
        & $appendLine (Normalize-Lf (Get-Content -Path $optExtLic -Raw -Encoding utf8))

        # Section 4: Verbatim Upstream Notices & Multi-Party Licenses
        & $appendSep '4. VERBATIM UPSTREAM NOTICES & MULTI-PARTY LICENSE DISCLOSURES'

        $specialSpecs = @(
            @{ Name = 'rusty-opus'; Files = @('LICENSE', 'NOTICE') },
            @{ Name = 'ring'; Files = @('LICENSE', 'LICENSE-other-bits', 'third_party\fiat\LICENSE') },
            @{ Name = 'encoding_rs'; Files = @('COPYRIGHT', 'LICENSE-WHATWG') },
            @{ Name = 'matchit'; Files = @('LICENSE', 'LICENSE.httprouter') },
            @{ Name = 'sha1_smol'; Files = @('LICENSE') },
            @{ Name = 'rustls-webpki'; Files = @('LICENSE') },
            @{ Name = 'exr'; Files = @('LICENSE.md') },
            @{ Name = 'icu_collections'; Files = @('LICENSE') },
            @{ Name = 'unicode-ident'; Files = @('LICENSE-UNICODE') },
            @{ Name = 'atomic-waker'; Files = @('LICENSE-THIRD-PARTY') },
            @{ Name = 'futures-lite'; Files = @('LICENSE-THIRD-PARTY') },
            @{ Name = 'parking'; Files = @('LICENSE-THIRD-PARTY') }
        )

        foreach ($spec in $specialSpecs) {
            $pkg = $normalCrates | Where-Object { $_.name -eq $spec.Name } | Select-Object -First 1
            if ($null -eq $pkg) { continue }
            $mdir = Split-Path -Parent $pkg.manifest_path
            & $appendLine ('-' * 80)
            & $appendLine "$($pkg.name) $($pkg.version) ($($pkg.license)) -- $($pkg.repository)"
            & $appendLine ('-' * 80)
            foreach ($rel in $spec.Files) {
                $full = Join-Path $mdir ($rel -replace '\\', '/')
                if (Test-Path $full) {
                    & $appendLine "[$rel]"
                    & $appendLine (Normalize-Lf (Get-Content -Path $full -Raw -Encoding utf8))
                    & $appendLine ''
                }
            }
            if ($spec.Name -eq 'ring') {
                & $appendLine '[Additional ring component attribution]'
                & $appendLine 'Portions of *ring* are sourced from BoringSSL under the Apache License 2.0'
                & $appendLine '(see root LICENSE) and ISC License, and from once_cell under MIT OR Apache-2.0.'
                & $appendLine ''
            }
        }

        # normpath third-party attribution (compact -- references Apache-2.0/MIT without repeating full 23KB text)
        $normpathPkg = $normalCrates | Where-Object { $_.name -eq 'normpath' } | Select-Object -First 1
        if ($null -ne $normpathPkg) {
            & $appendLine ('-' * 80)
            & $appendLine "normpath $($normpathPkg.version) ($($normpathPkg.license)) -- $($normpathPkg.repository)"
            & $appendLine ('-' * 80)
            & $appendLine 'Copyright (c) 2020 dylni (https://github.com/dylni)'
            & $appendLine 'Portions derived from The Rust Programming Language (https://github.com/rust-lang/rust)'
            & $appendLine 'licensed under MIT OR Apache-2.0.'
            & $appendLine ''
        }

        # Section 5: Copyright Notices for All Mandatory-Notice Permissive Crates
        # (All BSD-3-Clause, BSD-2-Clause, ISC, MIT-only, Unicode-3.0, BSL-1.0, Zlib, Unlicense/MIT crates)
        & $appendSep '5. COPYRIGHT NOTICES FOR THIRD-PARTY CRATES (BSD, ISC, MIT, UNICODE, BSL, ZLIB)'
        & $appendLine 'All crates dual-licensed under "MIT OR Apache-2.0" (or variants) are used under'
        & $appendLine 'the Apache License, Version 2.0 (see root LICENSE) and listed in Section 6.'
        & $appendLine 'The following crates require or benefit from explicit copyright notice'
        & $appendLine 'preservation under BSD, ISC, MIT, Unicode-3.0, BSL-1.0, or Zlib licenses:'
        & $appendLine ''

        foreach ($p in $normalCrates) {
            $lic = "$($p.license)"
            # Include if NOT pure Apache-2.0 and NOT offering Apache-2.0 as a top-level OR choice without AND
            $needsExplicitCp = $true
            if ($lic -in @('Apache-2.0', 'MIT OR Apache-2.0', 'Apache-2.0 OR MIT', 'MIT/Apache-2.0', 'Apache-2.0/MIT', 'MIT / Apache-2.0', 'Apache-2.0 / MIT', 'MIT OR Apache-2.0 OR Zlib', 'Zlib OR Apache-2.0 OR MIT', 'MIT OR Zlib OR Apache-2.0', 'Apache-2.0 OR ISC OR MIT', 'Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT', 'Apache-2.0 OR BSL-1.0', 'BSD-2-Clause OR Apache-2.0 OR MIT', 'BSD-3-Clause OR Apache-2.0', '0BSD OR MIT OR Apache-2.0', 'CC0-1.0 OR MIT-0 OR Apache-2.0', '0BSD', 'CC0-1.0', 'MPL-2.0')) {
                $needsExplicitCp = $false
            }
            if (-not $needsExplicitCp) { continue }
            $cps = Extract-CrateCopyrights -Pkg $p
            & $appendLine "* $($p.name) $($p.version) [$lic]"
            if (-not [string]::IsNullOrWhiteSpace($p.repository)) {
                & $appendLine "  Repository: $($p.repository)"
            }
            foreach ($cp in $cps) {
                & $appendLine "  $cp"
            }
        }

        # Section 6: Complete Inventory of All Active Compiled Rust Dependencies
        & $appendSep "6. COMPLETE COMPILED RUST DEPENDENCY INVENTORY ($($normalCrates.Count) CRATES)"
        & $appendLine "Target: $TargetTriple (VersyxDesk.exe, VersyxDesk-Host.exe, VersyxDesk-Server.exe)"
        & $appendLine ''
        foreach ($p in $normalCrates) {
            $repo = if ([string]::IsNullOrWhiteSpace($p.repository)) { '(no repository specified)' } else { $p.repository }
            & $appendLine "$($p.name) $($p.version) | $($p.license) | $repo"
        }

        # Section 7: Standard Permissive License Texts
        & $appendSep '7. STANDARD PERMISSIVE LICENSE TEXTS'

        & $appendLine '--- Apache License, Version 2.0 (Apache-2.0) ---'
        & $appendLine 'The full verbatim text of the Apache License, Version 2.0 is provided in the'
        & $appendLine 'root LICENSE file distributed alongside VersyxDesk and embedded in each binary.'
        & $appendLine ''

        & $appendLine '--- MIT License (MIT) ---'
        & $appendLine @'
Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
'@
        & $appendLine ''

        & $appendLine '--- BSD 3-Clause License (BSD-3-Clause) ---'
        & $appendLine @'
Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

3. Neither the name of the copyright holder nor the names of its
   contributors may be used to endorse or promote products derived from
   this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
'@
        & $appendLine ''

        & $appendLine '--- BSD 2-Clause License (BSD-2-Clause) ---'
        & $appendLine @'
Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
'@
        & $appendLine ''

        & $appendLine '--- ISC License (ISC) ---'
        & $appendLine @'
Permission to use, copy, modify, and/or distribute this software for any
purpose with or without fee is hereby granted, provided that the above
copyright notice and this permission notice appear in all copies.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES
WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF
MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR
ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN
ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF
OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.
'@
        & $appendLine ''

        & $appendLine '--- Boost Software License 1.0 (BSL-1.0) ---'
        & $appendLine @'
Boost Software License - Version 1.0 - August 17th, 2003

Permission is hereby granted, free of charge, to any person or organization
obtaining a copy of the software and accompanying documentation covered by
this license (the "Software") to use, reproduce, display, distribute,
execute, and transmit the Software, and to prepare derivative works of the
Software, and to permit third-parties to whom the Software is furnished to
do so, all subject to the following:

The copyright notices in the Software and this entire statement, including
the above license grant, this restriction and the following disclaimer,
must be included in all copies of the Software, in whole or in part, and
all derivative works of the Software, unless such copies or derivative
works are solely in the form of machine-executable object code generated by
a source language processor.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE, TITLE AND NON-INFRINGEMENT. IN NO EVENT
SHALL THE COPYRIGHT HOLDERS OR ANYONE DISTRIBUTING THE SOFTWARE BE LIABLE
FOR ANY DAMAGES OR OTHER LIABILITY, WHETHER IN CONTRACT, TORT OR OTHERWISE,
ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
DEALINGS IN THE SOFTWARE.
'@
        & $appendLine ''

        & $appendLine '--- zlib License (Zlib) ---'
        & $appendLine @'
This software is provided 'as-is', without any express or implied warranty. In
no event will the authors be held liable for any damages arising from the use of
this software.

Permission is granted to anyone to use this software for any purpose, including
commercial applications, and to alter it and redistribute it freely, subject to
the following restrictions:

1. The origin of this software must not be misrepresented; you must not claim
   that you wrote the original software. If you use this software in a product,
   an acknowledgment in the product documentation would be appreciated but is
   not required.

2. Altered source versions must be plainly marked as such, and must not be
   misrepresented as being the original software.

3. This notice may not be removed or altered from any source distribution.
'@
        & $appendLine ''

        & $appendLine '--- BSD Zero Clause License (0BSD) ---'
        & $appendLine @'
Permission to use, copy, modify, and/or distribute this software for any
purpose with or without fee is hereby granted.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES WITH
REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF MERCHANTABILITY
AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR ANY SPECIAL, DIRECT,
INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES WHATSOEVER RESULTING FROM
LOSS OF USE, DATA OR PROFITS, WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR
OTHER TORTIOUS ACTION, ARISING OUT OF OR IN CONNECTION WITH THE USE OR
PERFORMANCE OF THIS SOFTWARE.
'@
        & $appendLine ''

        & $appendLine '--- Creative Commons Zero v1.0 Universal (CC0-1.0) ---'
        & $appendLine 'The person who associated a work with this deed has dedicated the work to the'
        & $appendLine 'public domain by waiving all of his or her rights to the work worldwide under'
        & $appendLine 'copyright law, including all related and neighboring rights, to the extent'
        & $appendLine 'allowed by law. Full text: https://creativecommons.org/publicdomain/zero/1.0/legalcode'
        & $appendLine ''

        & $appendLine '--- The Unlicense (Unlicense) ---'
        & $appendLine 'This is free and unencumbered software released into the public domain.'
        & $appendLine 'For more information, please refer to https://unlicense.org/'

        $outPath = Join-Path $RepoRoot 'THIRD_PARTY_LICENSES.txt'
        $utf8NoBom = [System.Text.UTF8Encoding]::new($false)
        [System.IO.File]::WriteAllText($outPath, $sb.ToString(), $utf8NoBom)
        Write-Host "Wrote $outPath ($([math]::Round((Get-Item $outPath).Length / 1KB, 1)) KB)"

        # Also generate THIRD_PARTY_LICENSES_MOBILE.txt for iOS / Android store & GitHub APK distributions.
        Write-Host "Generating THIRD_PARTY_LICENSES_MOBILE.txt..."
        $msb = [System.Text.StringBuilder]::new(65536)
        $mLine = {
            param([string]$s = '')
            [void]$msb.Append($s).Append("`n")
        }
        $mSep = {
            param([string]$title)
            & $mLine ''
            & $mLine ('=' * 80)
            & $mLine $title
            & $mLine ('=' * 80)
            & $mLine ''
        }

        & $mLine 'VersyxDesk Mobile (iOS, iPadOS & Android) -- Third-Party Open Source Licenses'
        & $mLine '================================================================================'
        & $mLine ''
        & $mLine 'VersyxDesk is Copyright 2026 Versyx Digital and licensed under the'
        & $mLine 'Apache License, Version 2.0 (see the root LICENSE and NOTICE files).'
        & $mLine ''
        & $mLine 'This file contains third-party attribution notices, source-code availability'
        & $mLine 'notices, and dependency inventories for the native iOS/iPadOS and Android apps'
        & $mLine 'and the shared Rust FFI library `versyxdesk-mobile-core`.'
        & $mLine ''
        & $mLine 'Regenerate or verify with: pwsh -File scripts/audit-licenses.ps1 -Check'

        # Mobile Section 1: Bundled Fonts (OFL-1.1)
        & $mSep '1. BUNDLED FONTS -- GEIST & GEIST MONO (SIL OPEN FONT LICENSE 1.1)'
        & $mLine 'Bundled unmodified in VersyxDesk for iOS/iPadOS and VersyxDesk for Android:'
        & $mLine '  - Geist (Regular, Medium, SemiBold, Bold -- v1.800)'
        & $mLine '  - Geist Mono (Regular, Medium, SemiBold -- v1.701)'
        & $mLine 'Source: https://github.com/vercel/geist-font'
        & $mLine ''
        & $mLine (Normalize-Lf (Get-Content -Path $oflPath -Raw -Encoding utf8))

        # Mobile Section 2: Weak Copyleft Components (MPL-2.0)
        $uniffiVer = if ($null -ne $uniffiPkg) { $uniffiPkg.version } else { '0.29.5' }
        $mobOptExt = $mobileShippingNormalCrates | Where-Object { $_.name -eq 'option-ext' } | Select-Object -First 1
        & $mSep "2. WEAK COPYLEFT COMPONENTS -- MOZILLA UNIFFI $uniffiVer & option-ext (MPL-2.0)"
        & $mLine "Component 1: Mozilla UniFFI $uniffiVer (uniffi, uniffi_core, uniffi_macros, uniffi_meta, uniffi_internal_macros, uniffi_pipeline)"
        & $mLine 'License:     Mozilla Public License Version 2.0 (MPL-2.0)'
        & $mLine 'Status:      Unmodified Covered Software combined into an Apache-2.0 Larger Work'
        & $mLine '             pursuant to MPL-2.0 Section 3.3.'
        & $mLine 'Source Code Availability (MPL-2.0 Section 3.2):'
        & $mLine '  - https://github.com/mozilla/uniffi-rs'
        & $mLine "  - https://crates.io/crates/uniffi/$uniffiVer"
        & $mLine ''
        if ($null -ne $mobOptExt) {
            & $mLine "Component 2: option-ext $($mobOptExt.version) (transitive dependency of dirs -> dirs-sys)"
            & $mLine 'License:     Mozilla Public License Version 2.0 (MPL-2.0)'
            & $mLine 'Source Code Availability (MPL-2.0 Section 3.2):'
            & $mLine '  - https://github.com/soc/option-ext'
            & $mLine "  - https://crates.io/crates/option-ext/$($mobOptExt.version)"
            & $mLine ''
        }
        & $mLine (Normalize-Lf (Get-Content -Path $optExtLic -Raw -Encoding utf8))

        # Mobile Section 3: Verbatim Upstream Notices & Multi-Party Licenses (shared specs filtered to mobile SDK)
        & $mSep '3. VERBATIM UPSTREAM NOTICES & MULTI-PARTY LICENSE DISCLOSURES'
        foreach ($spec in $specialSpecs) {
            $pkg = $mobileShippingNormalCrates | Where-Object { $_.name -eq $spec.Name } | Select-Object -First 1
            if ($null -eq $pkg) { continue }
            $mdir = Split-Path -Parent $pkg.manifest_path
            & $mLine ('-' * 80)
            & $mLine "$($pkg.name) $($pkg.version) ($($pkg.license)) -- $($pkg.repository)"
            & $mLine ('-' * 80)
            foreach ($rel in $spec.Files) {
                $full = Join-Path $mdir ($rel -replace '\\', '/')
                if (Test-Path $full) {
                    & $mLine "[$rel]"
                    & $mLine (Normalize-Lf (Get-Content -Path $full -Raw -Encoding utf8))
                    & $mLine ''
                }
            }
            if ($spec.Name -eq 'ring') {
                & $mLine '[Additional ring component attribution]'
                & $mLine 'Portions of *ring* are sourced from BoringSSL under the Apache License 2.0'
                & $mLine '(see root LICENSE) and ISC License, and from once_cell under MIT OR Apache-2.0.'
                & $mLine ''
            }
        }

        $mobNormpathPkg = $mobileShippingNormalCrates | Where-Object { $_.name -eq 'normpath' } | Select-Object -First 1
        if ($null -ne $mobNormpathPkg) {
            & $mLine ('-' * 80)
            & $mLine "normpath $($mobNormpathPkg.version) ($($mobNormpathPkg.license)) -- $($mobNormpathPkg.repository)"
            & $mLine ('-' * 80)
            & $mLine 'Copyright (c) 2020 dylni (https://github.com/dylni)'
            & $mLine 'Portions derived from The Rust Programming Language (https://github.com/rust-lang/rust)'
            & $mLine 'licensed under MIT OR Apache-2.0.'
            & $mLine ''
        }

        # Mobile Section 4: Copyright Notices for Mandatory-Notice Permissive Mobile Crates
        & $mSep '4. COPYRIGHT NOTICES FOR THIRD-PARTY MOBILE CRATES (BSD, ISC, MIT, UNICODE, BSL, ZLIB)'
        & $mLine 'All crates dual-licensed under "MIT OR Apache-2.0" (or variants) are used under'
        & $mLine 'the Apache License, Version 2.0 (see root LICENSE) and listed in Section 7.'
        & $mLine 'The following mobile SDK crates require or benefit from explicit copyright notice'
        & $mLine 'preservation under BSD, ISC, MIT, Unicode-3.0, BSL-1.0, or Zlib licenses:'
        & $mLine ''
        $apacheCoveredLicenses = @(
            'Apache-2.0', 'MIT OR Apache-2.0', 'Apache-2.0 OR MIT', 'MIT/Apache-2.0', 'Apache-2.0/MIT',
            'MIT / Apache-2.0', 'Apache-2.0 / MIT', 'MIT OR Apache-2.0 OR Zlib', 'Zlib OR Apache-2.0 OR MIT',
            'MIT OR Zlib OR Apache-2.0', 'Apache-2.0 OR ISC OR MIT',
            'Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT', 'Apache-2.0 OR BSL-1.0',
            'BSD-2-Clause OR Apache-2.0 OR MIT', 'BSD-3-Clause OR Apache-2.0', '0BSD OR MIT OR Apache-2.0',
            'CC0-1.0 OR MIT-0 OR Apache-2.0', '0BSD', 'CC0-1.0', 'MPL-2.0'
        )
        foreach ($p in $mobileShippingNormalCrates) {
            $lic = "$($p.license)"
            if ($lic -in $apacheCoveredLicenses) { continue }
            $cps = Extract-CrateCopyrights -Pkg $p
            & $mLine "* $($p.name) $($p.version) [$lic]"
            if (-not [string]::IsNullOrWhiteSpace($p.repository)) {
                & $mLine "  Repository: $($p.repository)"
            }
            foreach ($cp in $cps) {
                & $mLine "  $cp"
            }
        }

        # Mobile Section 5: Android Runtime Libraries (Apache-2.0; zero Google Play Services / ML Kit)
        & $mSep "5. ANDROID RUNTIME OPEN SOURCE LIBRARIES ($($androidRuntimeEntries.Count) LIBRARIES)"
        & $mLine 'VersyxDesk for Android ships zero proprietary Google Play Services or ML Kit'
        & $mLine 'dependencies. JNA (dual-licensed Apache-2.0 OR LGPL-2.1-or-later) is used'
        & $mLine 'strictly under Apache-2.0 with /META-INF/LGPL2.1 excluded at packaging time.'
        & $mLine ''
        foreach ($entry in $androidRuntimeEntries) {
            & $mLine "ANDROID_RUNTIME | $entry"
        }

        # Mobile Section 6: iOS & iPadOS Runtime Dependencies
        & $mSep '6. IOS & IPADOS RUNTIME DEPENDENCIES'
        & $mLine 'VersyxDesk for iOS and iPadOS uses zero third-party SwiftPM packages or'
        & $mLine 'external CocoaPods/Carthage frameworks. Runtime dependencies consist strictly'
        & $mLine 'of Apple system SDK frameworks, internal C11 `VersyxAtomics`, bundled Geist'
        & $mLine 'fonts (OFL-1.1), and the shared `versyxdesk-mobile-core` static XCFramework.'

        # Mobile Section 7: Complete versyxdesk-mobile-core Rust Inventory (iOS U Android)
        & $mSep "7. COMPLETE MOBILE SDK RUST DEPENDENCY INVENTORY ($($mobileShippingNormalCrates.Count) CRATES)"
        & $mLine "Targets: $($MobileShippingTriples -join ', ') (versyxdesk-mobile-core normal dependencies)"
        & $mLine ''
        foreach ($p in $mobileShippingNormalCrates) {
            $repo = if ([string]::IsNullOrWhiteSpace($p.repository)) { '(no repository specified)' } else { $p.repository }
            & $mLine "$($p.name) $($p.version) | $($p.license) | $repo"
        }

        # Mobile Section 8: Standard Permissive License Texts (reused verbatim from desktop Section 7)
        $desktopText = $sb.ToString()
        $sec7Marker = ('=' * 80) + "`n7. STANDARD PERMISSIVE LICENSE TEXTS`n" + ('=' * 80)
        $sec7Idx = $desktopText.IndexOf($sec7Marker, [System.StringComparison]::Ordinal)
        if ($sec7Idx -lt 0) {
            throw 'Internal error: could not locate Section 7 standard license texts in desktop output.'
        }
        $sec7Body = $desktopText.Substring($sec7Idx + $sec7Marker.Length).TrimStart("`n").TrimEnd("`n")
        & $mSep '8. STANDARD PERMISSIVE LICENSE TEXTS'
        & $mLine $sec7Body

        $mobOutPath = Join-Path $RepoRoot 'THIRD_PARTY_LICENSES_MOBILE.txt'
        [System.IO.File]::WriteAllText($mobOutPath, $msb.ToString(), $utf8NoBom)
        Write-Host "Wrote $mobOutPath ($([math]::Round((Get-Item $mobOutPath).Length / 1KB, 1)) KB)"
    }

    # 3. Verify required legal files & sync with THIRD_PARTY_LICENSES.txt and THIRD_PARTY_LICENSES_MOBILE.txt
    $requiredFiles = @(
        'LICENSE',
        'NOTICE',
        'THIRD_PARTY_LICENSES.txt',
        'THIRD_PARTY_LICENSES_MOBILE.txt',
        'crates/versyxdesk-app/assets/fonts/OFL.txt',
        'crates/versyxdesk-app/assets/icons/LICENSE-LUCIDE.txt',
        'crates/versyxdesk-host/assets/icons/LICENSE-LUCIDE.txt'
    )
    foreach ($rel in $requiredFiles) {
        $p = Join-Path $RepoRoot $rel
        if (-not (Test-Path $p)) {
            $errors.Add("Missing required legal file: $rel")
        }
    }

    $appLucidePath = Join-Path $RepoRoot 'crates/versyxdesk-app/assets/icons/LICENSE-LUCIDE.txt'
    $hostLucidePath = Join-Path $RepoRoot 'crates/versyxdesk-host/assets/icons/LICENSE-LUCIDE.txt'
    if ((Test-Path $appLucidePath) -and (Test-Path $hostLucidePath)) {
        $appLucideNorm = Normalize-Lf (Get-Content -Path $appLucidePath -Raw -Encoding utf8)
        $hostLucideNorm = Normalize-Lf (Get-Content -Path $hostLucidePath -Raw -Encoding utf8)
        if ($appLucideNorm -cne $hostLucideNorm) {
            $errors.Add('crates/versyxdesk-app/assets/icons/LICENSE-LUCIDE.txt and crates/versyxdesk-host/assets/icons/LICENSE-LUCIDE.txt differ; keep both identical.')
        }
    }

    $oflCheckPath = Join-Path $RepoRoot 'crates/versyxdesk-app/assets/fonts/OFL.txt'
    if (Test-Path $oflCheckPath) {
        $oflText = Get-Content -Path $oflCheckPath -Raw -Encoding utf8
        if (-not $oflText.Contains('INCLUDING ANY GENERAL, SPECIAL, INDIRECT, INCIDENTAL, OR CONSEQUENTIAL')) {
            $errors.Add('crates/versyxdesk-app/assets/fonts/OFL.txt does not match verbatim SIL OFL 1.1 DISCLAIMER wording.')
        }
    }

    $noticePath = Join-Path $RepoRoot 'NOTICE'
    if (Test-Path $noticePath) {
        $noticeText = Get-Content -Path $noticePath -Raw -Encoding utf8
        $optExtCheck = $normalCrates | Where-Object { $_.name -eq 'option-ext' } | Select-Object -First 1
        $noticeSnippets = @(
            'Versyx Digital',
            'The Geist Project Authors',
            'Lucide Icons and Contributors',
            'option-ext',
            'https://github.com/soc/option-ext',
            'Xiph.Org'
        )
        if ($null -ne $optExtCheck) {
            $noticeSnippets += "option-ext $($optExtCheck.version)"
        }
        if ($null -ne $uniffiPkg) {
            $noticeSnippets += @(
                'https://github.com/mozilla/uniffi-rs',
                "Mozilla UniFFI $($uniffiPkg.version)",
                "https://crates.io/crates/uniffi/$($uniffiPkg.version)"
            )
        }
        foreach ($snip in $noticeSnippets) {
            if (-not $noticeText.Contains($snip)) {
                $errors.Add("NOTICE is missing mandatory attribution text: '$snip'")
            }
        }
    }

    $tpPath = Join-Path $RepoRoot 'THIRD_PARTY_LICENSES.txt'
    if (Test-Path $tpPath) {
        $tpText = Get-Content -Path $tpPath -Raw -Encoding utf8
        $mandatorySnippets = @(
            'SIL OPEN FONT LICENSE Version 1.1',
            'INCLUDING ANY GENERAL, SPECIAL, INDIRECT, INCIDENTAL, OR CONSEQUENTIAL',
            'The Geist Project Authors',
            'Lucide Icons and Contributors',
            'Cole Bemis',
            'Mozilla Public License Version 2.0',
            'https://github.com/soc/option-ext',
            'Xiph.Org, Skype Limited',
            'https://datatracker.ietf.org/ipr/1524/',
            'Brian Smith',
            'UNICODE LICENSE V3',
            'International Business Machines Corporation',
            'WHATWG'
        )
        foreach ($snip in $mandatorySnippets) {
            if (-not $tpText.Contains($snip)) {
                $errors.Add("THIRD_PARTY_LICENSES.txt is missing mandatory notice text: '$snip'")
            }
        }

        # Verify exact 1:1 crate inventory sync (Section 6)
        $listedEntries = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
        foreach ($line in ($tpText -split "`r?`n")) {
            if ($line -match '^([A-Za-z0-9_-]+) ([0-9][^ ]*) \| ([^|]+) \| ') {
                [void]$listedEntries.Add("$($Matches[1]) $($Matches[2]) | $($Matches[3].Trim())")
            }
        }

        $expectedEntries = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
        foreach ($p in $normalCrates) {
            $entry = "$($p.name) $($p.version) | $($p.license)"
            [void]$expectedEntries.Add($entry)
            if (-not $listedEntries.Contains($entry)) {
                $errors.Add("THIRD_PARTY_LICENSES.txt is missing compiled crate entry: '$entry' (run: pwsh -File scripts/audit-licenses.ps1 -Update)")
            }
        }
        foreach ($entry in $listedEntries) {
            if (-not $expectedEntries.Contains($entry)) {
                $errors.Add("THIRD_PARTY_LICENSES.txt contains stale/removed crate entry: '$entry' (run: pwsh -File scripts/audit-licenses.ps1 -Update)")
            }
        }
    }

    # Verify THIRD_PARTY_LICENSES_MOBILE.txt mandatory notices, Android runtime sync, and mobile Rust crate sync
    $mobTpPath = Join-Path $RepoRoot 'THIRD_PARTY_LICENSES_MOBILE.txt'
    if (Test-Path $mobTpPath) {
        $mobTpText = Get-Content -Path $mobTpPath -Raw -Encoding utf8
        $mobMandatorySnippets = @(
            'SIL OPEN FONT LICENSE Version 1.1',
            'The Geist Project Authors',
            'Mozilla Public License Version 2.0',
            'https://github.com/mozilla/uniffi-rs',
            'https://github.com/soc/option-ext',
            'Xiph.Org, Skype Limited',
            'https://datatracker.ietf.org/ipr/1524/',
            'Brian Smith',
            'UNICODE LICENSE V3',
            'International Business Machines Corporation',
            'MIT License (MIT)',
            'BSD 3-Clause License (BSD-3-Clause)',
            'BSD 2-Clause License (BSD-2-Clause)',
            'ISC License (ISC)',
            'zlib License (Zlib)',
            'com.google.oboe:oboe',
            'com.google.zxing:core',
            'net.java.dev.jna:jna'
        )
        if ($null -ne $uniffiPkg) {
            $mobMandatorySnippets += "Mozilla UniFFI $($uniffiPkg.version)"
        }
        foreach ($snip in $mobMandatorySnippets) {
            if (-not $mobTpText.Contains($snip)) {
                $errors.Add("THIRD_PARTY_LICENSES_MOBILE.txt is missing mandatory notice text: '$snip'")
            }
        }

        $listedAndroid = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
        $listedMobCrates = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
        foreach ($line in ($mobTpText -split "`r?`n")) {
            if ($line -match '^ANDROID_RUNTIME \| (.+)$') {
                [void]$listedAndroid.Add($Matches[1].Trim())
            } elseif ($line -match '^([A-Za-z0-9_-]+) ([0-9][^ ]*) \| ([^|]+) \| ') {
                [void]$listedMobCrates.Add("$($Matches[1]) $($Matches[2]) | $($Matches[3].Trim())")
            }
        }

        $expectedAndroid = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
        foreach ($entry in $androidRuntimeEntries) {
            [void]$expectedAndroid.Add($entry)
            if (-not $listedAndroid.Contains($entry)) {
                $errors.Add("THIRD_PARTY_LICENSES_MOBILE.txt is missing Android runtime entry: '$entry' (run: pwsh -File scripts/audit-licenses.ps1 -Update)")
            }
        }
        foreach ($entry in $listedAndroid) {
            if (-not $expectedAndroid.Contains($entry)) {
                $errors.Add("THIRD_PARTY_LICENSES_MOBILE.txt contains stale Android runtime entry: '$entry' (run: pwsh -File scripts/audit-licenses.ps1 -Update)")
            }
        }

        $expectedMobCrates = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
        foreach ($p in $mobileShippingNormalCrates) {
            $entry = "$($p.name) $($p.version) | $($p.license)"
            [void]$expectedMobCrates.Add($entry)
            if (-not $listedMobCrates.Contains($entry)) {
                $errors.Add("THIRD_PARTY_LICENSES_MOBILE.txt is missing mobile Rust crate entry: '$entry' (run: pwsh -File scripts/audit-licenses.ps1 -Update)")
            }
        }
        foreach ($entry in $listedMobCrates) {
            if (-not $expectedMobCrates.Contains($entry)) {
                $errors.Add("THIRD_PARTY_LICENSES_MOBILE.txt contains stale mobile Rust crate entry: '$entry' (run: pwsh -File scripts/audit-licenses.ps1 -Update)")
            }
        }
    }

    if ($errors.Count -gt 0) {
        Write-Host ''
        Write-Host "LICENSE AUDIT FAILED ($($errors.Count) issue(s)):" -ForegroundColor Red
        foreach ($e in $errors) {
            Write-Host "  - $e" -ForegroundColor Red
        }
        exit 1
    }

    Write-Host "LICENSE AUDIT PASSED: Desktop ($($normalCrates.Count) compiled + $($buildOnlyCrates.Count) build crates), Mobile SDK ($mobileAuditedCount multi-target crates), Swift/iOS, Android Gradle ($gradleAuditedCount declarations), bundled fonts/icons, THIRD_PARTY_LICENSES.txt, and THIRD_PARTY_LICENSES_MOBILE.txt are compliant." -ForegroundColor Green
}
finally {
    Pop-Location
}
