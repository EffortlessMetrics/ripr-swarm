use std::path::Path;

pub(super) fn argument(path: &Path) -> Result<&str, String> {
    let text = path
        .to_str()
        .ok_or_else(|| format!("cannot represent Git clone path {path:?} as UTF-8"))?;
    #[cfg(windows)]
    return windows_argument(text)
        .ok_or_else(|| format!("unsupported Windows Git clone path {path:?}"));
    #[cfg(not(windows))]
    Ok(text)
}

// Microsoft's "Naming Files, Paths, and Namespaces" and "Maximum Path Length
// Limitation" distinguish verbatim names from Win32 names. Git for Windows
// accepts the latter. Only translate a deliberately narrow subset of local
// drive directories, without rebuilding, case-folding or normalizing the path.
#[cfg(any(windows, test))]
fn windows_argument(text: &str) -> Option<&str> {
    let bytes = text.as_bytes();
    let separator = |b: &u8| matches!(b, b'\\' | b'/');
    if !matches!(bytes, [a, b, b'?' | b'.', c, ..] if separator(a) && separator(b) && separator(c))
    {
        return Some(text);
    }
    let drive_path = text.strip_prefix(r"\\?\")?;
    let [drive, b':', b'\\', ..] = drive_path.as_bytes() else {
        return None;
    };
    // Both arguments name directories. Use the legacy directory budget and
    // reserve space for the terminating NUL without relying on host settings.
    if !drive.is_ascii_alphabetic() || drive_path.encode_utf16().count() >= 248 {
        return None;
    }
    let rest = drive_path.get(3..)?;
    if rest.is_empty() || rest.split('\\').all(ordinary_component) {
        Some(drive_path)
    } else {
        None
    }
}

#[cfg(any(windows, test))]
fn ordinary_component(name: &str) -> bool {
    if name.is_empty()
        || name.ends_with([' ', '.'])
        || !name
            .chars()
            .all(|ch| ch.is_alphanumeric() || matches!(ch, ' ' | '.' | '-' | '_'))
    {
        return false;
    }
    // DOS devices also match before extensions, including superscript digits.
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"))
            .is_some_and(|n| {
                matches!(
                    n,
                    "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_and_verbatim_git_arguments_match_for_both_directories() {
        // These lexical fixtures use the same Windows spelling on every host.
        let drive = 'F';
        for relative in ["source é", r"owned with spaces\publish-stage"] {
            let ordinary = format!(r"{drive}:\fixture\{relative}");
            let path = ordinary.as_str();
            let verbatim = format!(r"\\?\{path}");
            assert_eq!(windows_argument(path), Some(path));
            assert_eq!(windows_argument(&verbatim), Some(path));
        }
        let share = r"\\server\share\folder";
        assert_eq!(windows_argument(share), Some(share));
    }

    #[test]
    fn refuses_namespace_changes_and_ambiguous_or_long_drive_paths() {
        for path in [
            r"\\?\UNC\server\share\dir",
            r"\\?\Volume{abc}\dir",
            r"\\.\C:\dir",
            r"//?/C:/dir",
            r"\\?\C:relative",
            r"\\?\C:\a\..\b",
            r"\\?\C:\a\.\b",
            r"\\?\C:\a\\b",
            r"\\?\C:\a/b",
            r"\\?\C:\dir.",
            r"\\?\C:\dir ",
            r"\\?\C:\NUL .tar.gz",
            r"\\?\C:\lpt².txt",
            r"\\?\C:\conout$",
            r"\\?\C:\dir:stream",
            r"\\?\C:\SHORT~1",
        ] {
            assert_eq!(windows_argument(path), None, "{path}");
        }
        // A non-BMP letter occupies two Windows code units.
        let drive = 'C';
        let within = format!(r"{drive}:\{}", "𝒜".repeat(122));
        assert_eq!(
            windows_argument(&format!(r"\\?\{within}")),
            Some(within.as_str())
        );
        assert_eq!(windows_argument(&format!(r"\\?\{within}a")), None);
    }

    #[cfg(unix)]
    #[test]
    fn unix_preserves_literal_windows_spelling_and_refuses_lossy_text() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let literal = r"\\?\C:\source";
        assert_eq!(argument(Path::new(literal)).ok(), Some(literal));
        let non_utf8 = Path::new(OsStr::from_bytes(b"source\xff"));
        assert_eq!(
            argument(non_utf8),
            Err(format!(
                "cannot represent Git clone path {non_utf8:?} as UTF-8"
            ))
        );
    }
}
