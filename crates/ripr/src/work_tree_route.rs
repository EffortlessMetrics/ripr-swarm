//! The route from a bare repository root to a work tree (#15297 review).
//!
//! `check`, `pilot`, `init` and `doctor` each refuse a bare repository root,
//! and each names the same next action, so one owner writes it. It sits
//! beside the analysis, which assembles the refusal, and the output and CLI
//! adapters, which print the line; the analysis may not import those.
//!
//! The commands name the repository's physical path, so they work from any
//! directory: a bare `git worktree add <path>` would act on whatever
//! repository the caller stands in. A repository whose `HEAD` resolves lends
//! a work tree through `--git-dir`; one with no commit has nothing to check
//! out, so the route is a clone, a first commit and a push; one whose `HEAD`
//! names no commit while another ref holds one is asked for that ref. `<path>`
//! is the new work-tree directory the user chooses.

use std::path::Path;
use std::time::Duration;

use crate::agent::loop_commands::shell_arg;
use crate::git::run_git_output_with_deadline;
use crate::output::path::{absolute_command_root_display, command_root_display};

/// How long each question put to Git about the repository may take. The
/// doctor gives each of its tools the same.
const ROUTE_TOOL_TIMEOUT: Duration = Duration::from_secs(5);

/// What Git says about the commit a bare repository can check out.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum BareHead {
    /// `HEAD` names a commit, which a new work tree checks out.
    Resolves,
    /// `HEAD` names nothing and no ref holds a commit: the repository has none.
    Empty,
    /// `HEAD` names nothing while a ref holds a commit: the first such ref in
    /// Git's own order that Git shows to peel to a commit, a branch, a tag or
    /// a remote-tracking ref; a ref that holds a blob or a tree is passed over,
    /// because a work tree cannot check it out. The string is the name the
    /// route gives `git worktree add` for that ref ([`checkout_name`]).
    Headless(String),
    /// As [`BareHead::Headless`], for the ref whose name holds bytes that are
    /// not UTF-8. No command this output can hold spells that name, so the
    /// work tree is detached at the commit. The string is the full ID of the
    /// commit the same Git listing reports beside the ref.
    Detached(String),
    /// Git did not answer, or no ref it lists peels to a commit while the
    /// listing was cut short, so none of the above can be claimed.
    Unconfirmed,
}

/// How many refs the route reads to find one that holds a commit.
const MAX_ROUTE_REFS: usize = 64;

fn bare_head(root: &Path) -> BareHead {
    // `HEAD^{commit}` succeeds only when `HEAD` peels to a commit.
    let resolved = run_git_output_with_deadline(
        root,
        &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"],
        Some(ROUTE_TOOL_TIMEOUT),
    );
    match resolved {
        Ok(output) if output.status.success() => return BareHead::Resolves,
        // Exit 1 is Git's own "no such revision"; 128 (not a repository, a
        // refused repository) claims nothing.
        Ok(output) if output.status.code() == Some(1) => {}
        Ok(_) | Err(_) => return BareHead::Unconfirmed,
    }
    // `HEAD` names nothing. That is an empty repository only when no ref at
    // all holds a commit: a bare repository can hold pushed branches while
    // `HEAD` still names the branch it was created with, and it can hold its
    // commit under a tag or a remote-tracking ref alone. A ref can also hold
    // a blob or a tree, so each is read with the type of the object it names
    // and, for a tag, of the object it peels to, and with the ID of the
    // commit, for a ref whose name this output cannot spell.
    let count = format!("--count={MAX_ROUTE_REFS}");
    let refs = run_git_output_with_deadline(
        root,
        &[
            "for-each-ref",
            count.as_str(),
            "--format=%(refname) %(objecttype) %(*objecttype) %(objectname) %(*objectname)",
        ],
        Some(ROUTE_TOOL_TIMEOUT),
    );
    match refs {
        Ok(output) if output.status.success() => listed_head(&output.stdout),
        Ok(_) | Err(_) => BareHead::Unconfirmed,
    }
}

/// What a `for-each-ref` listing holds for a repository whose `HEAD` names
/// nothing, read as bytes: Git prints a ref's name as the bytes it holds, and
/// a name need not be UTF-8 (#15548 review). A ref name cannot hold a space,
/// a tab or a line end, so one line is one ref and a space ends a field.
fn listed_head(listing: &[u8]) -> BareHead {
    // Git ends its listing with a line feed; a line without it is read too.
    let lines = listing.strip_suffix(b"\n").unwrap_or(listing);
    if lines.is_empty() {
        return BareHead::Empty;
    }
    let mut listed = 0;
    for line in lines.split(|byte| *byte == b'\n') {
        listed += 1;
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if let Some(head) = commit_ref(line) {
            return head;
        }
    }
    if listed >= MAX_ROUTE_REFS {
        // Cut short with no commit seen: a later ref may hold one.
        BareHead::Unconfirmed
    } else {
        BareHead::Empty
    }
}

/// What one `for-each-ref` line holds for a work tree: nothing, unless the
/// object the ref names, or the object a tag peels to, is a commit. The line
/// is the ref's full name, the type of the object it names, the type of the
/// object a tag peels to (empty for anything else), the ID of the object it
/// names and the ID of the object a tag peels to (empty for anything else).
fn commit_ref(line: &[u8]) -> Option<BareHead> {
    let mut fields = line.split(|byte| *byte == b' ');
    let reference = fields.next()?;
    let named = fields.next()?;
    let peeled = fields.next()?;
    let named_id = fields.next()?;
    let peeled_id = fields.next();
    // A tag's own ID names the tag: the commit is the one it peels to.
    let commit_id = if named == b"commit" {
        named_id
    } else if named == b"tag" && peeled == b"commit" {
        peeled_id?
    } else {
        return None;
    };
    if !reference.starts_with(b"refs/") {
        return None;
    }
    Some(match std::str::from_utf8(reference) {
        Ok(reference) => BareHead::Headless(checkout_name(reference)),
        Err(_) => BareHead::Detached(commit_id_text(commit_id)?),
    })
}

/// An object ID as Git prints it: 40 hexadecimal digits under SHA-1, 64 under
/// SHA-256. Anything else is not an ID a work tree can be placed at.
fn commit_id_text(id: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(id).ok()?;
    let id_length = matches!(text.len(), 40 | 64);
    (id_length && text.bytes().all(|byte| byte.is_ascii_hexdigit())).then(|| text.to_owned())
}

/// The name the route gives `git worktree add <path> <name>` for a ref the
/// listing showed to hold a commit. A branch is named by its own name, the one
/// form in which `worktree add` checks the branch out: given in full, it
/// detaches `HEAD` at the commit. `worktree add` reads a name as a branch
/// before anything else, so a tag of the same name does not come between. A
/// branch whose own name begins with `-` would be read as an option, so it is
/// named in full and the work tree is detached at its commit. A tag or a
/// remote-tracking ref is checked out detached either way and is named in
/// full, which nothing else answers to.
fn checkout_name(reference: &str) -> String {
    match reference.strip_prefix("refs/heads/") {
        Some(branch) if !branch.starts_with('-') => branch.to_owned(),
        _ => reference.to_owned(),
    }
}

/// The route from a bare repository root to a work tree (#15297 review).
/// `<path>` is the new work-tree directory the user chooses. `Err` when the
/// root cannot be bound to one shell argument.
pub(crate) fn bare_root_work_tree_route(root: &Path) -> Result<String, String> {
    let bound = match root.canonicalize() {
        Ok(resolved) => command_root_display(root, &resolved)?,
        Err(_) => absolute_command_root_display(root)?,
    };
    let repository = shell_arg(&bound);
    let add = format!("git --git-dir={repository} worktree add <path>");
    require_single_line_command(&add)?;
    match bare_head(root) {
        BareHead::Resolves => Ok(format!(
            "Check out a work tree from it with `{add}` (`<path>` is the new work-tree \
             directory; the command works from any directory). Git uses the final directory name \
             as the branch name. For a name with spaces, quote the path and choose a new branch \
             with `git --git-dir={repository} worktree add -b <branch> <path>`"
        )),
        BareHead::Empty => Ok(format!(
            "This bare repository has no commits yet, so there is nothing to check out: \
             clone it with `git clone {repository} <path>`, make the first commit there and \
             push it"
        )),
        BareHead::Headless(reference) => Ok(format!(
            "This bare repository's `HEAD` names no commit, so a new work tree has nothing to \
             check out until it does: check out a commit that exists with `{add} {}` (`<path>` \
             is the new work-tree directory; the command works from any directory)",
            shell_arg(&reference)
        )),
        BareHead::Detached(commit) => Ok(format!(
            "This bare repository's `HEAD` names no commit, so a new work tree has nothing to \
             check out until it does: check out a commit that exists with `git \
             --git-dir={repository} worktree add --detach <path> {commit}` (the commit's full ID \
             stands in for a ref whose name cannot be written in this output, so the new work \
             tree is on no branch; `<path>` is the new work-tree directory; the command works \
             from any directory)"
        )),
        BareHead::Unconfirmed => Ok(format!(
            "Check out a work tree from it with `{add}` (`<path>` is the new work-tree \
             directory), or, if it has no commits yet, clone it with `git clone {repository} \
             <path>` and make the first commit there"
        )),
    }
}

/// [`bare_root_work_tree_route`] for a caller that prints a line, not a
/// `Result`: when the root cannot be bound, the route names no command.
pub(crate) fn bare_root_work_tree_route_or_plain(root: &Path) -> String {
    bare_root_work_tree_route(root).unwrap_or_else(|error| {
        format!("Check out a work tree from it ({error}), then use that work tree's root")
    })
}

/// A command with a line end in it is not one command that can be pasted.
pub(crate) fn require_single_line_command(line: &str) -> Result<(), String> {
    if line.contains('\n') || line.contains('\r') {
        Err(
            "selected root cannot be represented as one pasteable command line; rerun doctor from a parent using a single-line alias"
                .to_string(),
        )
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests;
