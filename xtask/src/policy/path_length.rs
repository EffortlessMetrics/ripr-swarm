//! Repository path length bound (#17379).
//!
//! `cargo install --git` checks the whole repository out with libgit2 under
//! `%USERPROFILE%\.cargo\git\checkouts\<name>-<16 hex>\<7 hex>\`. Windows
//! refuses a path of 260 UTF-16 units or more (MAX_PATH counts the trailing
//! NUL) unless `core.longpaths` is set, so one long tracked path breaks the
//! documented install on a default Windows machine.
//!
//! The bound is derived from the worst default prefix: `C:\Users\` (9), a
//! 20-character user name (the Windows maximum), `\.cargo\git\checkouts\`
//! (22), `ripr-swarm-` (11), 16 hex, `\`, 7 hex and `\` give 87 units, which
//! leaves 172 of the 259 usable. [`MAX_REPO_PATH_UTF16`] keeps 7 more in hand
//! for temporary and lock suffixes. A custom `CARGO_HOME` deeper than the
//! default still needs `core.longpaths`; that is a user choice, not a default.

/// Longest repository-relative path, in UTF-16 code units, that may be
/// committed.
pub(crate) const MAX_REPO_PATH_UTF16: usize = 165;

/// Violations for every tracked or addable (untracked, not ignored) path over
/// the bound. Untracked files count so a new long path fails before commit.
pub(crate) fn repo_path_length_violations() -> Result<Vec<String>, String> {
    let listing = crate::run::run_output_bytes(
        "git",
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
    )
    .map_err(|error| format!("list repository paths for the length bound: {error}"))?;
    let listing = String::from_utf8_lossy(&listing);
    Ok(path_length_violations(listing.split('\0')))
}

fn path_length_violations<'a>(paths: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    paths
        .filter(|path| !path.is_empty() && seen.insert(*path))
        .filter_map(|path| {
            let units = path.encode_utf16().count();
            (units > MAX_REPO_PATH_UTF16).then(|| {
                format!(
                    "path too long for a default Windows git checkout: {path} ({units} > {MAX_REPO_PATH_UTF16} characters)\n  preferred: shorten a directory or file name; `cargo install --git` on Windows fails with `path too long` past this bound (#17379)"
                )
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{MAX_REPO_PATH_UTF16, path_length_violations};

    #[test]
    fn bound_plus_worst_default_prefix_fits_windows_max_path() {
        let prefix = r"C:\Users\abcdefghijklmnopqrst\.cargo\git\checkouts\ripr-swarm-3f4291d6c08e6f1f\867f21b\";
        assert_eq!(prefix.encode_utf16().count(), 87);
        assert!(prefix.encode_utf16().count() + MAX_REPO_PATH_UTF16 < 260);
    }

    #[test]
    fn path_at_bound_passes_and_one_over_fails() {
        let at = "a".repeat(MAX_REPO_PATH_UTF16);
        let over = "b".repeat(MAX_REPO_PATH_UTF16 + 1);
        let violations = path_length_violations([at.as_str(), over.as_str(), ""].into_iter());
        assert_eq!(violations.len(), 1);
        assert!(violations[0].contains(&over));
        assert!(violations[0].contains(&format!(
            "({} > {MAX_REPO_PATH_UTF16} characters)",
            MAX_REPO_PATH_UTF16 + 1
        )));
    }

    #[test]
    fn counts_utf16_units_not_bytes() {
        // U+00E9 is two UTF-8 bytes but one UTF-16 unit; a byte count would
        // refuse this path.
        let path = "\u{e9}".repeat(MAX_REPO_PATH_UTF16);
        assert!(path.len() > MAX_REPO_PATH_UTF16);
        assert!(path_length_violations(std::iter::once(path.as_str())).is_empty());
        // A non-BMP character is two UTF-16 units.
        let wide = "\u{1F600}".repeat(MAX_REPO_PATH_UTF16 / 2 + 1);
        assert_eq!(
            path_length_violations(std::iter::once(wide.as_str())).len(),
            1
        );
    }

    #[test]
    fn duplicate_listing_reports_once() {
        let over = "c".repeat(MAX_REPO_PATH_UTF16 + 1);
        let violations = path_length_violations([over.as_str(), over.as_str()].into_iter());
        assert_eq!(violations.len(), 1);
    }
}
