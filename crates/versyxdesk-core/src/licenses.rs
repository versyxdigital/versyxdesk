use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Verbatim VersyxDesk license text (`LICENSE` — Apache License, Version 2.0).
pub const VERSYXDESK_LICENSE: &str = include_str!("../../../LICENSE");

/// Verbatim VersyxDesk attribution and third-party summary (`NOTICE`).
pub const VERSYXDESK_NOTICE: &str = include_str!("../../../NOTICE");

/// Complete third-party open-source licenses, font/icon notices, MPL-2.0 source
/// disclosure, upstream NOTICE files, and compiled dependency inventory
/// (`THIRD_PARTY_LICENSES.txt`).
pub const THIRD_PARTY_LICENSES: &str = include_str!("../../../THIRD_PARTY_LICENSES.txt");

const SECTION_1_HEADING: &str = "1. BUNDLED FONTS";
const SECTION_3_HEADING: &str = "3. WEAK COPYLEFT COMPONENT";
const SECTION_4_HEADING: &str = "4. VERBATIM UPSTREAM NOTICES";
const SECTION_6_HEADING: &str = "6. COMPLETE COMPILED RUST DEPENDENCY INVENTORY";
const SECTION_7_HEADING: &str = "7. STANDARD PERMISSIVE LICENSE TEXTS";

fn is_section_divider_line(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.len() >= 16 && trimmed.bytes().all(|b| b == b'=')
}

/// Extracts a range of lines from `text` starting at the section heading matching
/// `start_heading_prefix` (including its preceding `====` divider when present) and ending
/// immediately before `end_heading_prefix` (excluding its preceding `====` divider),
/// handling both LF (`\n`) and CRLF (`\r\n`) checkouts cleanly.
fn extract_section_range(
    text: &str,
    start_heading_prefix: &str,
    end_heading_prefix: Option<&str>,
) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let Some(mut start_idx) = lines
        .iter()
        .position(|line| line.trim().starts_with(start_heading_prefix))
    else {
        return text.trim().to_string();
    };
    if start_idx > 0 && is_section_divider_line(lines[start_idx - 1]) {
        start_idx -= 1;
    }

    let mut end_idx = match end_heading_prefix {
        Some(prefix) => lines[start_idx + 1..]
            .iter()
            .position(|line| line.trim().starts_with(prefix))
            .map(|rel| start_idx + 1 + rel)
            .unwrap_or(lines.len()),
        None => lines.len(),
    };
    if end_idx > start_idx && end_idx < lines.len() && is_section_divider_line(lines[end_idx - 1]) {
        end_idx -= 1;
    }
    while end_idx > start_idx && lines[end_idx - 1].trim().is_empty() {
        end_idx -= 1;
    }
    lines[start_idx..end_idx].join("\n")
}

/// Extracts Sections 1 & 2 of [`THIRD_PARTY_LICENSES`] (Geist / Geist Mono SIL OFL-1.1
/// and Lucide ISC / Feather MIT notices), memoized after first access.
pub fn fonts_and_icons_licenses_excerpt() -> &'static str {
    static CACHE: OnceLock<String> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            extract_section_range(
                THIRD_PARTY_LICENSES,
                SECTION_1_HEADING,
                Some(SECTION_3_HEADING),
            )
        })
        .as_str()
}

/// Extracts Section 3 of [`THIRD_PARTY_LICENSES`] (`option-ext` MPL-2.0
/// source-availability notice and full MPL-2.0 text), memoized after first access.
pub fn mpl2_license_excerpt() -> &'static str {
    static CACHE: OnceLock<String> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            extract_section_range(
                THIRD_PARTY_LICENSES,
                SECTION_3_HEADING,
                Some(SECTION_4_HEADING),
            )
        })
        .as_str()
}

/// Extracts Sections 4–7 of [`THIRD_PARTY_LICENSES`] (verbatim upstream notices,
/// crate copyrights, compiled crate inventory, and permissive license texts),
/// memoized after first access.
pub fn crates_licenses_excerpt() -> &'static str {
    static CACHE: OnceLock<String> = OnceLock::new();
    CACHE
        .get_or_init(|| extract_section_range(THIRD_PARTY_LICENSES, SECTION_4_HEADING, None))
        .as_str()
}

/// Returns the exact count of compiled Rust crates listed in Section 6 of
/// [`THIRD_PARTY_LICENSES`], memoized after first access.
pub fn compiled_crate_count() -> usize {
    static CACHE: OnceLock<usize> = OnceLock::new();
    *CACHE.get_or_init(|| {
        let section = extract_section_range(
            THIRD_PARTY_LICENSES,
            SECTION_6_HEADING,
            Some(SECTION_7_HEADING),
        );
        section
            .lines()
            .filter(|line| {
                let mut parts = line.split(" | ");
                let Some(name_ver) = parts.next() else {
                    return false;
                };
                let Some(license) = parts.next() else {
                    return false;
                };
                let Some(_repo) = parts.next() else {
                    return false;
                };
                !license.trim().is_empty()
                    && name_ver.split_once(' ').is_some_and(|(name, ver)| {
                        !name.is_empty()
                            && ver.as_bytes().first().is_some_and(u8::is_ascii_digit)
                    })
            })
            .count()
    })
}

/// Returns the compiled version of `option-ext` listed in [`THIRD_PARTY_LICENSES`],
/// memoized after first access.
pub fn option_ext_version() -> &'static str {
    static CACHE: OnceLock<&'static str> = OnceLock::new();
    CACHE.get_or_init(|| {
        for line in THIRD_PARTY_LICENSES.lines() {
            if let Some(rest) = line.strip_prefix("option-ext ")
                && let Some((ver, _)) = rest.split_once(" | ")
                && !ver.trim().is_empty()
            {
                return ver.trim();
            }
        }
        "0.2.0"
    })
}

fn normalize_lf(input: &str) -> String {
    input.replace("\r\n", "\n").replace('\r', "\n")
}

/// Builds the complete self-contained legal notice bundle (`NOTICE` + `LICENSE` +
/// `THIRD_PARTY_LICENSES.txt`) with uniform LF line endings for CLI `--licenses`
/// output and file export.
pub fn combined_license_bundle() -> String {
    let notice = normalize_lf(VERSYXDESK_NOTICE);
    let license = normalize_lf(VERSYXDESK_LICENSE);
    let third_party = normalize_lf(THIRD_PARTY_LICENSES);
    let mut out = String::with_capacity(notice.len() + license.len() + third_party.len() + 512);
    out.push_str(notice.trim_end());
    out.push_str(
        "\n\n================================================================================\n\
         VERSYXDESK LICENSE -- APACHE LICENSE, VERSION 2.0\n\
         ================================================================================\n\n",
    );
    out.push_str(license.trim_end());
    out.push_str(
        "\n\n================================================================================\n\
         THIRD-PARTY LICENSES & NOTICES\n\
         ================================================================================\n\n",
    );
    out.push_str(third_party.trim_end());
    out.push('\n');
    out
}

/// Writes [`combined_license_bundle`] to `stdout`, cleanly ignoring `BrokenPipe` when
/// piped to a truncating pager or command.
pub fn write_licenses_to_stdout() {
    let bundle = combined_license_bundle();
    let mut stdout = std::io::stdout().lock();
    if let Err(err) = stdout.write_all(bundle.as_bytes())
        && err.kind() != std::io::ErrorKind::BrokenPipe
    {
        let _ = writeln!(std::io::stderr(), "Failed writing licenses to stdout: {err}");
    }
}

struct TempLicenseFileGuard {
    path: Option<PathBuf>,
}

impl Drop for TempLicenseFileGuard {
    fn drop(&mut self) {
        if let Some(p) = self.path.take() {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Atomically exports the complete self-contained license bundle to
/// `<dir>/VersyxDesk-Licenses-v<version>.txt` (defaulting to the user's Downloads folder,
/// falling back to `CONFIG_STORE.get_data_dir()` when `dir` is `None`).
///
/// Validates the directory chain against symlinks and NTFS junctions (while allowing benign
/// Windows Cloud Files / OneDrive reparse tags), writes to an owner-ACL-restricted temp file,
/// syncs to disk, and atomically renames into place.
pub fn export_licenses_bundle_atomic(dir: Option<&Path>) -> Result<PathBuf, String> {
    let base_dir = match dir {
        Some(d) => d.to_path_buf(),
        None => dirs::download_dir()
            .unwrap_or_else(|| crate::store::config::CONFIG_STORE.get_data_dir()),
    };
    crate::desktop::native_proto::validate_dir_chain_no_disallowed_reparse(&base_dir)
        .map_err(|e| format!("Refused unsafe license export directory: {e}"))?;
    if let Ok(meta) = std::fs::symlink_metadata(&base_dir) {
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err("License export directory is a symlink or not a directory.".into());
        }
    } else {
        std::fs::create_dir_all(&base_dir)
            .map_err(|e| format!("Failed creating license export directory: {e}"))?;
        crate::desktop::native_proto::validate_dir_chain_no_disallowed_reparse(&base_dir)
            .map_err(|e| format!("Refused unsafe license export directory: {e}"))?;
    }

    let filename = format!("VersyxDesk-Licenses-v{}.txt", crate::core_version());
    let path = base_dir.join(filename);
    if let Ok(meta) = std::fs::symlink_metadata(&path)
        && (meta.file_type().is_symlink()
            || crate::desktop::native_proto::is_disallowed_reparse_path(&path).unwrap_or(true))
    {
        return Err(format!(
            "Refusing to overwrite symlink or disallowed reparse point: {}",
            path.display()
        ));
    }

    let tmp_path = base_dir.join(format!(
        ".vxd-licenses-{}.tmp",
        uuid::Uuid::new_v4().simple()
    ));
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp_path)
        .map_err(|e| format!("Failed creating temporary license file: {e}"))?;
    // Create RAII cleanup guard only after `create_new` succeeded so a failed open
    // can never unlink an unrelated pre-existing file.
    let mut guard = TempLicenseFileGuard {
        path: Some(tmp_path.clone()),
    };
    let body = combined_license_bundle();
    f.write_all(body.as_bytes())
        .map_err(|e| format!("Failed writing license bundle: {e}"))?;
    f.sync_all()
        .map_err(|e| format!("Failed syncing license bundle: {e}"))?;
    drop(f);
    if let Err(err) = crate::store::config::restrict_path_to_owner(&tmp_path) {
        tracing::warn!(
            "Failed restricting temporary license file ACL on {}: {err}",
            tmp_path.display()
        );
    }
    std::fs::rename(&tmp_path, &path)
        .map_err(|e| format!("Failed committing license bundle: {e}"))?;
    guard.path = None;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_licenses_contain_all_mandatory_notices() {
        assert!(VERSYXDESK_LICENSE.contains("Apache License"));
        assert!(VERSYXDESK_LICENSE.contains("Version 2.0, January 2004"));

        assert!(VERSYXDESK_NOTICE.contains("Versyx Digital"));
        assert!(VERSYXDESK_NOTICE.contains("The Geist Project Authors"));
        assert!(VERSYXDESK_NOTICE.contains("Lucide Icons and Contributors"));
        assert!(VERSYXDESK_NOTICE.contains("option-ext"));
        assert!(VERSYXDESK_NOTICE.contains("https://github.com/soc/option-ext"));
        assert!(VERSYXDESK_NOTICE.contains("Xiph.Org"));

        for required in [
            "SIL OPEN FONT LICENSE Version 1.1",
            "INCLUDING ANY GENERAL, SPECIAL, INDIRECT, INCIDENTAL, OR CONSEQUENTIAL",
            "The Geist Project Authors",
            "Lucide Icons and Contributors",
            "Cole Bemis",
            "Mozilla Public License Version 2.0",
            "https://github.com/soc/option-ext",
            "Xiph.Org, Skype Limited",
            "https://datatracker.ietf.org/ipr/1524/",
            "Brian Smith",
            "UNICODE LICENSE V3",
            "International Business Machines Corporation",
            "WHATWG",
            "BSD 3-Clause License",
            "BSD 2-Clause License",
            "ISC License",
            "MIT License",
        ] {
            assert!(
                THIRD_PARTY_LICENSES.contains(required),
                "THIRD_PARTY_LICENSES missing mandatory text: {required}"
            );
        }

        let fonts = fonts_and_icons_licenses_excerpt();
        assert!(fonts.contains("SIL OPEN FONT LICENSE Version 1.1"));
        assert!(fonts.contains("Cole Bemis"));
        assert!(!fonts.contains("Mozilla Public License Version 2.0"));
        assert!(!fonts.ends_with("================"));

        let mpl = mpl2_license_excerpt();
        assert!(mpl.contains("Mozilla Public License Version 2.0"));
        assert!(mpl.contains("https://github.com/soc/option-ext"));
        assert!(!mpl.contains("Xiph.Org, Skype Limited"));
        assert!(!mpl.ends_with("================"));

        let crates = crates_licenses_excerpt();
        assert!(crates.contains("Xiph.Org, Skype Limited"));
        assert!(crates.contains("COMPLETE COMPILED RUST DEPENDENCY INVENTORY"));

        assert!(
            compiled_crate_count() >= 500,
            "compiled_crate_count should reflect full Section 6 inventory"
        );
        assert!(
            option_ext_version()
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_digit),
            "option_ext_version should parse a semantic version"
        );
    }

    #[test]
    fn section_extractor_handles_crlf_without_orphaned_dividers() {
        let crlf = THIRD_PARTY_LICENSES.replace('\n', "\r\n");
        let fonts = extract_section_range(&crlf, SECTION_1_HEADING, Some(SECTION_3_HEADING));
        assert!(fonts.starts_with("================"));
        assert!(fonts.contains("SIL OPEN FONT LICENSE Version 1.1"));
        assert!(fonts.contains("Cole Bemis"));
        assert!(!fonts.contains("3. WEAK COPYLEFT COMPONENT"));
        assert!(
            !fonts.lines().last().is_some_and(is_section_divider_line),
            "CRLF slice must not end with an orphaned divider bar"
        );

        let mpl = extract_section_range(&crlf, SECTION_3_HEADING, Some(SECTION_4_HEADING));
        assert!(mpl.starts_with("================"));
        assert!(mpl.contains("Mozilla Public License Version 2.0"));
        assert!(!mpl.contains("4. VERBATIM UPSTREAM NOTICES"));
        assert!(
            !mpl.lines().last().is_some_and(is_section_divider_line),
            "CRLF MPL slice must not end with an orphaned divider bar"
        );

        let combined = combined_license_bundle();
        assert!(
            !combined.contains('\r'),
            "combined_license_bundle should emit uniform LF line endings"
        );
    }

    #[test]
    fn export_licenses_bundle_writes_complete_atomic_file() {
        let dir = std::env::temp_dir().join(format!(
            "versyxdesk-license-export-test-{}",
            uuid::Uuid::new_v4()
        ));
        let path = export_licenses_bundle_atomic(Some(&dir)).expect("export should succeed");
        let text = std::fs::read_to_string(&path).expect("exported file should be readable");
        assert!(text.contains("Apache License"));
        assert!(text.contains("SIL OPEN FONT LICENSE Version 1.1"));
        assert!(text.contains("Mozilla Public License Version 2.0"));
        assert!(text.contains("Xiph.Org, Skype Limited"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
