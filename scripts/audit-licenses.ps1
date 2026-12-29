<#
.SYNOPSIS
    Audits VersyxDesk dependency licenses for Apache-2.0 compatibility and generates or verifies
    THIRD_PARTY_LICENSES.txt against the locked Windows target Cargo dependency graph.

.PARAMETER Update
    Regenerates THIRD_PARTY_LICENSES.txt from the locked x86_64-pc-windows-msvc Cargo dependency graph
    and local Cargo registry license files, then runs the full compliance check.

.PARAMETER Check
    Verifies workspace license metadata, SPDX license compatibility across all active compiled
    normal and build dependencies, presence of mandatory legal files, and exact sync between
    Cargo.lock and THIRD_PARTY_LICENSES.txt. (Default mode when neither -Update nor -Check is passed.)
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
$WorkspacePackages = @('versyxdesk-core', 'versyxdesk-host', 'versyxdesk-app')
$MobileWorkspacePackages = @('versyxdesk-mobile-core')
$ExpectedWorkspaceLicense = 'Apache-2.0'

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
        [string[]]$ExtraArgs = @()
    )
    $treeArgs = @('tree', '--locked', '-p', $Package, '--target', $TargetTriple, '--edges', $Edges, '--prefix', 'none', '--format', '{p}') + $ExtraArgs
    $raw = & cargo @treeArgs 2>&1
    if ($LASTEXITCODE -ne 0) {
        throw "cargo tree failed for $Package ($Edges): $($raw -join "`n")"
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
    Write-Host "Running VersyxDesk license audit (target: $TargetTriple)..."

    $metaJson = & cargo metadata --locked --format-version 1 --filter-platform $TargetTriple --all-features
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

    # 2b. Audit cross-platform mobile SDK crates (default normal+build + optional --features cli)
    $mobileNormalKeys = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
    $mobileAllKeys = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
    foreach ($mobPkg in $MobileWorkspacePackages) {
        foreach ($k in (Get-CargoTreeCrates -Package $mobPkg -Edges 'normal')) {
            [void]$mobileNormalKeys.Add($k)
            [void]$mobileAllKeys.Add($k)
        }
        foreach ($k in (Get-CargoTreeCrates -Package $mobPkg -Edges 'normal,build')) {
            [void]$mobileAllKeys.Add($k)
        }
        foreach ($k in (Get-CargoTreeCrates -Package $mobPkg -Edges 'normal,build' -ExtraArgs @('--features', 'cli'))) {
            [void]$mobileAllKeys.Add($k)
        }
    }

    $mobileAuditedCount = 0
    $uniffiPkg = $null
    foreach ($k in ($mobileAllKeys | Sort-Object)) {
        $p = $pkgMap[$k]
        if ($null -eq $p) {
            $errors.Add("Resolved mobile crate '$k' missing from cargo metadata.")
            continue
        }
        if ($wsSet.Contains($p.id)) { continue }
        $mobileAuditedCount++
        if ($p.name -eq 'uniffi') { $uniffiPkg = $p }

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
    Write-Host "Checked $mobileAuditedCount mobile SDK crates (default + cli)."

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
        $oflPath = Join-Path $RepoRoot 'crates\versyxdesk-app\assets\fonts\OFL.txt'
        if (-not (Test-Path $oflPath)) { throw "Missing $oflPath" }
        & $appendLine (Normalize-Lf (Get-Content -Path $oflPath -Raw -Encoding utf8))

        # Section 2: Bundled Icons (Lucide ISC + Feather MIT)
        & $appendSep '2. BUNDLED ICONS -- LUCIDE ICONS (ISC) & FEATHER-DERIVED ICONS (MIT)'
        & $appendLine 'Bundled in VersyxDesk.exe, VersyxDesk-Host.exe, and gpui-kit-assets.'
        & $appendLine 'Source: https://lucide.dev / https://github.com/lucide-icons/lucide'
        & $appendLine ''
        $lucidePath = Join-Path $RepoRoot 'crates\versyxdesk-app\assets\icons\LICENSE-LUCIDE.txt'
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
                $full = Join-Path $mdir $rel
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
    }

    # 3. Verify required legal files & sync with THIRD_PARTY_LICENSES.txt
    $requiredFiles = @(
        'LICENSE',
        'NOTICE',
        'THIRD_PARTY_LICENSES.txt',
        'crates\versyxdesk-app\assets\fonts\OFL.txt',
        'crates\versyxdesk-app\assets\icons\LICENSE-LUCIDE.txt',
        'crates\versyxdesk-host\assets\icons\LICENSE-LUCIDE.txt'
    )
    foreach ($rel in $requiredFiles) {
        $p = Join-Path $RepoRoot $rel
        if (-not (Test-Path $p)) {
            $errors.Add("Missing required legal file: $rel")
        }
    }

    $appLucidePath = Join-Path $RepoRoot 'crates\versyxdesk-app\assets\icons\LICENSE-LUCIDE.txt'
    $hostLucidePath = Join-Path $RepoRoot 'crates\versyxdesk-host\assets\icons\LICENSE-LUCIDE.txt'
    if ((Test-Path $appLucidePath) -and (Test-Path $hostLucidePath)) {
        $appLucideNorm = Normalize-Lf (Get-Content -Path $appLucidePath -Raw -Encoding utf8)
        $hostLucideNorm = Normalize-Lf (Get-Content -Path $hostLucidePath -Raw -Encoding utf8)
        if ($appLucideNorm -cne $hostLucideNorm) {
            $errors.Add('crates\versyxdesk-app\assets\icons\LICENSE-LUCIDE.txt and crates\versyxdesk-host\assets\icons\LICENSE-LUCIDE.txt differ; keep both identical.')
        }
    }

    $oflCheckPath = Join-Path $RepoRoot 'crates\versyxdesk-app\assets\fonts\OFL.txt'
    if (Test-Path $oflCheckPath) {
        $oflText = Get-Content -Path $oflCheckPath -Raw -Encoding utf8
        if (-not $oflText.Contains('INCLUDING ANY GENERAL, SPECIAL, INDIRECT, INCIDENTAL, OR CONSEQUENTIAL')) {
            $errors.Add('crates\versyxdesk-app\assets\fonts\OFL.txt does not match verbatim SIL OFL 1.1 DISCLAIMER wording.')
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

    if ($errors.Count -gt 0) {
        Write-Host ''
        Write-Host "LICENSE AUDIT FAILED ($($errors.Count) issue(s)):" -ForegroundColor Red
        foreach ($e in $errors) {
            Write-Host "  - $e" -ForegroundColor Red
        }
        exit 1
    }

    Write-Host "LICENSE AUDIT PASSED: All workspace manifests, $($normalCrates.Count) compiled crates, $($buildOnlyCrates.Count) build crates, $mobileAuditedCount mobile SDK crates, bundled fonts/icons, and THIRD_PARTY_LICENSES.txt are compliant." -ForegroundColor Green
}
finally {
    Pop-Location
}
