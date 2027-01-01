//! Shared native path identity; presentation stays in the facade.

use std::path::Path;

/// Whether this host's default filesystem compares path names without regard
/// to case: Windows (NTFS) and macOS (default APFS). Linux stays
/// case-sensitive. Assumes the default case-insensitive APFS volume on macOS.
/// This is the single host predicate for case-folding path
/// identity; separator and verbatim-prefix handling stays keyed on Windows.
pub const fn host_paths_case_insensitive() -> bool {
    cfg!(any(windows, target_os = "macos"))
}

/// Whether this host's default filesystem also treats canonically equivalent
/// Unicode spellings (NFC/NFD) of a name as one file: macOS APFS. Windows
/// NTFS and Linux preserve the exact code points, so they stay distinct.
pub const fn host_paths_normalization_insensitive() -> bool {
    cfg!(target_os = "macos")
}

/// Shared owner of path-identity keys: two paths name the same file for a
/// path-string comparator exactly when their keys are equal.
/// `backslash_is_separator` rewrites `\` to `/` and is `true` only where `\` is
/// a separator (Windows, or a drive/UNC spelling); on Unix `\` is an ordinary
/// filename byte, so `a\b.rs` and `a/b.rs` stay distinct. `case_insensitive`
/// folds case per code point, conservatively: a character folds to its
/// lowercase only when that is a single code point that upper-cases straight
/// back to it, so one-way folds never merge names NTFS keeps distinct: the
/// Kelvin, Ohm and Angstrom signs, and `U+1E9E` (it lowercases to `ß`, but `ß`
/// uppercases to `SS`, so the round trip fails). Case tables are the current
/// Rust Unicode tables, so newer letters (Georgian Mtavruli, Cherokee small
/// letters) fold and could over-merge on an old NTFS volume whose `$UpCase`
/// predates them (accepted; very narrow). This
/// can still miss equivalences the filesystem makes (e.g. `ς` vs `σ`), which
/// only keeps files apart. On a host that also ignores normalization
/// ([`host_paths_normalization_insensitive`], macOS) it additionally folds
/// canonically equivalent NFC/NFD spellings through the partial table in
/// `path_unicode`. A caller that passes `false` for both never folds.
/// A path that is not valid UTF-8 keys on its exact encoded bytes
/// behind a NUL marker (a path cannot contain NUL, so it cannot collide with a
/// UTF-8 path's key) and is never folded or rewritten, so two distinct
/// non-UTF-8 paths never collapse.
pub fn path_identity_key_on(
    path: &Path,
    backslash_is_separator: bool,
    case_insensitive: bool,
) -> String {
    path_identity_key_with(
        path,
        backslash_is_separator,
        case_insensitive,
        case_insensitive && host_paths_normalization_insensitive(),
    )
}

/// Lowercase `ch` only when the fold is a reversible single-code-point pair.
/// `U+0130` (multi-code-point lowercase) and one-way folds (`U+212A` Kelvin,
/// `U+1E9E`) keep their own spelling so they cannot merge with another name.
fn conservative_lowercase(ch: char) -> char {
    let mut lower = ch.to_lowercase();
    let (Some(single), None) = (lower.next(), lower.next()) else {
        return ch;
    };
    let mut upper = single.to_uppercase();
    match (upper.next(), upper.next()) {
        (Some(back), None) if back == ch => single,
        _ => ch,
    }
}

/// [`path_identity_key_on`] with canonical-equivalence folding explicit, so
/// the macOS rule is testable on every host. `normalization_insensitive` is
/// valid on its own (`case_insensitive == false`): it then folds only
/// canonical equivalence. The fold is one pass of per-character NFD from the
/// partial `path_unicode` table with no canonical reordering of combining
/// marks, so Hangul, Indic scripts and out-of-order mark sequences are
/// intentionally not folded and stay distinct (fail closed).
pub fn path_identity_key_with(
    path: &Path,
    backslash_is_separator: bool,
    case_insensitive: bool,
    normalization_insensitive: bool,
) -> String {
    let Some(text) = path.to_str() else {
        let mut key = String::from("\0");
        for byte in path.as_os_str().as_encoded_bytes() {
            key.push_str(&format!("{byte:02x}"));
        }
        return key;
    };
    let text = if backslash_is_separator {
        text.replace('\\', "/")
    } else {
        text.to_string()
    };
    if !case_insensitive && !normalization_insensitive {
        return text;
    }
    let mut key = String::with_capacity(text.len());
    for ch in text.chars() {
        let mut piece = String::new();
        if normalization_insensitive {
            crate::path_unicode::decompose_into(ch, &mut piece);
        } else {
            piece.push(ch);
        }
        for part in piece.chars() {
            key.push(if case_insensitive {
                conservative_lowercase(part)
            } else {
                part
            });
        }
    }
    key
}

/// [`path_identity_key_on`] with the host rules: `\` separates only on Windows
/// and case folds per [`host_paths_case_insensitive`].
pub fn path_identity_key(path: &Path) -> String {
    path_identity_key_on(path, cfg!(windows), host_paths_case_insensitive())
}

#[cfg(test)]
mod tests;
