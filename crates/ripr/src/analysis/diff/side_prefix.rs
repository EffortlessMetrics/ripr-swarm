//! #15103: a patch git wrote under `diff.mnemonicPrefix=true` names its two
//! sides `i/`, `w/`, `c/` or `o/` instead of `a/` and `b/`. Read with the
//! prefix as part of the path, every changed file looks absent from the
//! working tree. This module recognizes such a section from its `diff --git`
//! header and respells its header and `---`/`+++` markers with the canonical
//! prefixes, so the rest of the parser reads one spelling.
//!
//! The reading is taken only when the header carries two *different* mnemonic
//! prefixes over the *same* remaining path. A `--no-prefix` patch for a real
//! top-level directory named `i/` repeats one token on both sides, and a
//! `--no-prefix` rename between `i/x` and `w/x` announces itself with rename
//! metadata, which withdraws the reading (see [`MnemonicSides::raw_header`]).
//! Arbitrary `--src-prefix`/`--dst-prefix` values are not guessed.

use std::borrow::Cow;

/// The prefix pairs git writes under `diff.mnemonicPrefix` (index, working
/// tree, commit, object), in both orders because `-R` swaps the sides.
const PAIRS: [(u8, u8); 8] = [
    (b'i', b'w'),
    (b'w', b'i'),
    (b'c', b'w'),
    (b'w', b'c'),
    (b'c', b'i'),
    (b'i', b'c'),
    (b'o', b'w'),
    (b'w', b'o'),
];

/// One `diff --git` section whose sides use a mnemonic prefix pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MnemonicSides {
    old: u8,
    new: u8,
    /// The shared path as the header spells it, with the closing quote of a
    /// quoted token.
    path: String,
    raw_header: String,
    canonical_header: String,
}

impl MnemonicSides {
    /// Read `raw` as a `diff --git` header with mnemonic side prefixes.
    pub(super) fn of_header(raw: &str) -> Option<Self> {
        let line = raw.trim_end_matches('\r');
        let marker = line.strip_prefix("diff --git ")?;
        // Both sides spell the same path behind a one-letter prefix, so the
        // separating space sits exactly in the middle. A space is one byte
        // and never part of a multi-byte sequence, so both halves are text.
        let middle = marker.len() / 2;
        if marker.len() % 2 == 0 || marker.as_bytes().get(middle) != Some(&b' ') {
            return None;
        }
        let (old_token, new_token) = (marker.get(..middle)?, marker.get(middle + 1..)?);
        // Git quotes each side independently, but equal paths quote alike.
        let lead = usize::from(old_token.starts_with('"'));
        let side = |token: &str| {
            let bytes = token.as_bytes();
            (lead == usize::from(token.starts_with('"')) && bytes.get(lead + 1) == Some(&b'/'))
                .then(|| bytes.get(lead).copied())
                .flatten()
        };
        let (old, new) = (side(old_token)?, side(new_token)?);
        let (old_path, new_path) = (old_token.get(lead + 2..)?, new_token.get(lead + 2..)?);
        if !PAIRS.contains(&(old, new)) || old_path.is_empty() || old_path != new_path {
            return None;
        }
        let quote = &old_token[..lead];
        let ending = &raw[line.len()..];
        Some(Self {
            old,
            new,
            path: old_path.to_owned(),
            raw_header: raw.to_owned(),
            canonical_header: format!("diff --git {quote}a/{old_path} {quote}b/{new_path}{ending}"),
        })
    }

    /// The header as git wrote it, for a section that turns out to carry
    /// rename metadata: its two tokens are then two real paths.
    pub(super) fn raw_header(&self) -> &str {
        &self.raw_header
    }

    /// The header with `a/` and `b/` in place of the mnemonic prefixes.
    pub(super) fn canonical_header(&self) -> &str {
        &self.canonical_header
    }

    /// A `--- ` or `+++ ` marker of this section with its mnemonic prefix
    /// respelled as `a/` or `b/`; any other line is returned unchanged. The
    /// marker must name the header's own path (git may add a tab and a
    /// timestamp, or a carriage return, behind it), so a later plain section
    /// for a real `w/` directory is not this section's marker.
    pub(super) fn canonical_marker<'a>(&self, raw: &'a str) -> Cow<'a, str> {
        for (marker, side, canonical) in [("--- ", self.old, 'a'), ("+++ ", self.new, 'b')] {
            let Some(token) = raw.strip_prefix(marker) else {
                continue;
            };
            let lead = usize::from(token.starts_with('"'));
            let bytes = token.as_bytes();
            let names_this_path = token
                .get(lead + 2..)
                .and_then(|rest| rest.strip_prefix(self.path.as_str()))
                .is_some_and(|tail| {
                    tail.is_empty() || tail.starts_with('\t') || tail.starts_with('\r')
                });
            if bytes.get(lead) == Some(&side)
                && bytes.get(lead + 1) == Some(&b'/')
                && names_this_path
            {
                return Cow::Owned(format!(
                    "{marker}{}{canonical}{}",
                    &token[..lead],
                    &token[lead + 1..]
                ));
            }
        }
        Cow::Borrowed(raw)
    }
}

#[cfg(test)]
mod tests;
