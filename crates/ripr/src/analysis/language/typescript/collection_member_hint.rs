//! #18940: name the member of a lookup collection no source mentions.
//!
//! `const reserved = new Set(["break", "throw"]);` read through
//! `reserved.has(name)` changes what the exported caller returns for one
//! input only: the member on the changed row. When no indexed source spells
//! that member as a string outside the collection, no test appears to pass
//! it, so the missing-evidence line names it as the input to add. The
//! reading is a text fact about the indexed sources. It never moves the
//! class: a member a test does spell is not thereby observed, and a test
//! that builds the member another way (an object key, a table loaded from a
//! file this adapter does not index) is not seen, which the sentence says.

use super::*;
use std::collections::HashSet;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Removed members read by their own pass over the sources, per owner. A
/// member still in the collection costs nothing after the owner's one pass;
/// a removed one is not in that pass, and a rename of every row must not
/// cost one workspace scan per row.
const MAX_REMOVED_MEMBER_SCANS: usize = 16;

/// What one owner's changed rows share: whether the run read every source,
/// and the collection read once. Lives in the owner's line context, so a
/// thousand changed rows of one collection scan the workspace once.
#[derive(Debug, Default)]
pub(crate) struct CollectionMemberScan {
    /// Set by the diff-owning driver when no source was refused by a read
    /// limit. A source that was not read cannot be said not to mention a
    /// member, so nothing is named without it.
    pub(crate) workspace_read_complete: bool,
    collection: OnceLock<Option<LiteralCollection>>,
    removed_member_scans: AtomicUsize,
}

impl CollectionMemberScan {
    /// A scan for a context derived from another: same run, nothing read.
    pub(crate) fn for_same_run(&self) -> Self {
        Self {
            workspace_read_complete: self.workspace_read_complete,
            ..Self::default()
        }
    }
}

/// A lookup collection's members, and those some indexed source spells as a
/// string literal outside the collection's own rows.
#[derive(Debug)]
struct LiteralCollection {
    members: HashSet<String>,
    spelled_elsewhere: HashSet<String>,
}

/// The string a row holds when its only code is one quoted member with an
/// optional trailing comma (`  "throw",`). An empty string is a member row
/// too. A row with an escape, a template substitution, a second token or a
/// comment is `None`.
fn sole_string_member(row: &str) -> Option<&str> {
    let row = row.trim();
    let row = row.strip_suffix(',').unwrap_or(row).trim_end();
    let quote = row.chars().next().filter(|ch| matches!(ch, '"' | '\''))?;
    let inner = row.strip_prefix(quote)?.strip_suffix(quote)?;
    (!inner.contains(['"', '\'', '`', '\\', '\n'])).then_some(inner)
}

/// Whether `source` calls `name.has(` or `name.includes(` on the bare
/// binding (not on `other.name` or `rename`) in code: comments and string
/// contents are masked first.
fn membership_is_tested(source: &str, name: &str) -> bool {
    let masked = ts_mask_literals_and_comments(source);
    let source = masked.as_str();
    [".has(", ".includes("].iter().any(|method| {
        let needle = format!("{name}{method}");
        source.match_indices(&needle).any(|(at, _)| {
            !source[..at].chars().next_back().is_some_and(|ch| {
                crate::analysis::is_name_letter(ch) || matches!(ch, '_' | '$' | '.')
            })
        })
    })
}

/// Whether the owner's declaration is `const NAME = new Set([` or
/// `const NAME = [` (with an optional type annotation or type argument)
/// opened on its first row and left open there, so every later row up to the
/// closing one is a member row.
fn opens_a_literal_collection(first_row: &str, name: &str) -> bool {
    let row = first_row.trim();
    let row = row.strip_prefix("export ").unwrap_or(row);
    let Some(rest) = row.strip_prefix("const ") else {
        return false;
    };
    let Some(rest) = rest.trim_start().strip_prefix(name) else {
        return false;
    };
    if rest
        .chars()
        .next()
        .is_some_and(|ch| crate::analysis::is_name_letter(ch) || matches!(ch, '_' | '$'))
    {
        return false;
    }
    let Some((annotation, initializer)) = rest.split_once('=') else {
        return false;
    };
    if annotation.contains(['(', '{', ',']) {
        return false;
    }
    let initializer = initializer.trim();
    if initializer == "[" {
        return true;
    }
    let Some(set) = initializer.strip_prefix("new Set") else {
        return false;
    };
    let set = match set.strip_prefix('<') {
        Some(typed) => match typed.split_once('>') {
            Some((argument, after)) if !argument.contains(['<', '(']) => after,
            _ => return false,
        },
        None => set,
    };
    set == "(["
}

/// Whether `row` only closes the literal: `]` or `])`, an optional
/// `as const`, an optional `;`. A tail that transforms the members
/// (`].map(...)`) or passes more arguments is not read.
fn closes_a_literal_collection(row: &str) -> bool {
    let row = row.trim();
    let row = row.strip_suffix(';').unwrap_or(row).trim_end();
    let row = row.strip_suffix(')').unwrap_or(row).trim_end();
    let row = row.strip_suffix("as const").unwrap_or(row).trim_end();
    row == "]"
}

/// Adds to `spelled` every member of `members` that `text` holds between a
/// pair of matching quotes on one row. One pass: at each quote, the text up
/// to the next quote of the same kind is looked up, which finds exactly the
/// occurrences of `"member"`, `'member'` and `` `member` `` because a
/// member holds no quote.
fn collect_spelled_members(
    text: &str,
    members: &HashSet<String>,
    longest: usize,
    spelled: &mut HashSet<String>,
) {
    let bytes = text.as_bytes();
    for (at, quote) in bytes.iter().enumerate() {
        if !matches!(quote, b'"' | b'\'' | b'`') {
            continue;
        }
        let window_end = bytes.len().min(at + 2 + longest);
        let Some(length) = bytes[at + 1..window_end]
            .iter()
            .position(|byte| byte == quote || *byte == b'\n')
        else {
            continue;
        };
        if bytes[at + 1 + length] != *quote {
            continue;
        }
        if let Some(member) = text.get(at + 1..at + 1 + length)
            && members.contains(member)
            && !spelled.contains(member)
        {
            spelled.insert(member.to_string());
        }
    }
}

/// The members of `members` some indexed source spells as a string literal
/// outside rows `first_row..=last_row` (1-based) of the owner's file.
fn spelled_outside_the_collection(
    members: &HashSet<String>,
    owner_file: &str,
    first_row: usize,
    last_row: usize,
    sources: &std::collections::HashMap<PathBuf, String>,
) -> HashSet<String> {
    let longest = members.iter().map(String::len).max().unwrap_or(0);
    let mut spelled = HashSet::new();
    for (path, source) in sources {
        if normalized_path(path) == owner_file {
            for (index, row) in source.lines().enumerate() {
                if index + 1 < first_row || index + 1 > last_row {
                    collect_spelled_members(row, members, longest, &mut spelled);
                }
            }
        } else {
            collect_spelled_members(source, members, longest, &mut spelled);
        }
    }
    spelled
}

/// The owner read as a lookup collection, or `None` unless every part of
/// the shape is read: a `const` array or `Set` literal opened on its first
/// row and only closed on its last, every row between one quoted member (or
/// blank), and a membership test on the binding in the code of its file.
fn read_literal_collection(
    owner: &TypeScriptOwner,
    sources: &std::collections::HashMap<PathBuf, String>,
) -> Option<LiteralCollection> {
    let owner_file = normalized_path(&owner.file);
    let owner_source = match sources.get(&owner.file) {
        Some(source) => source,
        None => sources
            .iter()
            .find(|(path, _)| normalized_path(path) == owner_file)
            .map(|(_, source)| source)?,
    };
    let rows: Vec<&str> = owner_source.lines().collect();
    let first = rows.get(owner.start_line.checked_sub(1)?)?;
    let last = rows.get(owner.end_line.checked_sub(1)?)?;
    if owner.end_line <= owner.start_line
        || !opens_a_literal_collection(first, &owner.name)
        || !closes_a_literal_collection(last)
    {
        return None;
    }
    let mut members = HashSet::new();
    for row in rows.get(owner.start_line..owner.end_line - 1)? {
        if row.trim().is_empty() {
            continue;
        }
        let member = sole_string_member(row)?;
        if !member.is_empty() {
            members.insert(member.to_string());
        }
    }
    if !membership_is_tested(owner_source, &owner.name) {
        return None;
    }
    let spelled_elsewhere = spelled_outside_the_collection(
        &members,
        &owner_file,
        owner.start_line,
        owner.end_line,
        sources,
    );
    Some(LiteralCollection {
        members,
        spelled_elsewhere,
    })
}

/// The members the change adds to or removes from a module-level lookup
/// collection that no indexed source spells as a string literal outside the
/// collection. Empty unless the run read every source, the owner reads as a
/// lookup collection ([`read_literal_collection`]), and the changed row
/// (and its old text, when there is one) is one quoted member. A removed
/// member past [`MAX_REMOVED_MEMBER_SCANS`] for the owner is not named.
pub(crate) fn ts_unmentioned_collection_members(
    owner: &TypeScriptOwner,
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
    sources: &std::collections::HashMap<PathBuf, String>,
    scan: &CollectionMemberScan,
) -> Vec<String> {
    if !scan.workspace_read_complete
        || owner.class_name.is_some()
        || line <= owner.start_line
        || line >= owner.end_line
    {
        return Vec::new();
    }
    let Some(added) = sole_string_member(line_text) else {
        return Vec::new();
    };
    let removed = match old_line_text {
        Some(old) => match sole_string_member(old) {
            Some(member) => Some(member),
            None => return Vec::new(),
        },
        None => None,
    };
    if removed == Some(added) {
        return Vec::new();
    }
    let Some(collection) = scan
        .collection
        .get_or_init(|| read_literal_collection(owner, sources))
    else {
        return Vec::new();
    };
    removed
        .into_iter()
        .chain([added])
        .filter(|member| !member.is_empty())
        .filter(|member| {
            if collection.members.contains(*member) {
                return !collection.spelled_elsewhere.contains(*member);
            }
            // A removed member is not in the collection any more: read it
            // with its own pass, a bounded number of times per owner.
            if scan.removed_member_scans.fetch_add(1, Ordering::Relaxed) >= MAX_REMOVED_MEMBER_SCANS
            {
                return false;
            }
            let one: HashSet<String> = [member.to_string()].into_iter().collect();
            spelled_outside_the_collection(
                &one,
                &normalized_path(&owner.file),
                owner.start_line,
                owner.end_line,
                sources,
            )
            .is_empty()
        })
        .map(str::to_string)
        .collect()
}

/// The sentence the missing-evidence line gains for those members, or
/// `None` when there is none to name.
pub(crate) fn ts_unmentioned_member_sentence(
    members: &[String],
    collection: &str,
    entries: &str,
) -> Option<String> {
    let named = members
        .iter()
        .map(|member| format!("`{member}`"))
        .collect::<Vec<_>>();
    match named.as_slice() {
        [] => None,
        [one] => Some(format!(
            " No indexed source spells the changed member {one} as a string literal outside this collection, so no test appears to pass it; unless one builds it another way, add a case that passes it to a caller of `{collection}` ({entries})."
        )),
        many => Some(format!(
            " No indexed source spells the changed members {} as string literals outside this collection, so no test appears to pass them; unless one builds them another way, add a case that passes each to a caller of `{collection}` ({entries}).",
            many.join(" and ")
        )),
    }
}

/// Whether workspace discovery reached every source: a walk cut short at its
/// limit, one that passed over a symlink or junction, or one that could not
/// list a directory or read an entry may have missed a test that spells the
/// member, so the hint stays off (#18940).
pub(crate) fn ts_workspace_walk_is_complete(
    truncated: bool,
    skipped_links: usize,
    unlisted_entries: usize,
) -> bool {
    !truncated && skipped_links == 0 && unlisted_entries == 0
}
