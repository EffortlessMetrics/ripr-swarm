//! One frozen docs qualification inventory, including every unlanded queue entry.
//!
//! The workflow fetches protected main and freezes its commit separately from the
//! event base and checkout. A queue base may still contain provisional work. A
//! net base-to-head diff also loses edit/revert obligations, so retain each
//! first-parent entry between the accepted anchor and the event base, then the
//! event's own delta. No ref is rewritten and no prefix proof is inferred.
use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};

pub const FILE_ENV: &str = "RIPR_DOCS_QUALIFICATION_SCOPE";
const PROTECTED_ENV: &str = "RIPR_DOCS_PROTECTED_MAIN";
const BASE_ENV: &str = "RIPR_DOCS_EVENT_BASE";
const HEAD_ENV: &str = "RIPR_DOCS_EVENT_HEAD";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Change {
    pub status: String,
    pub path: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    pub base: String,
    pub head: String,
    pub changes: Vec<Change>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Scope {
    pub protected_main: String,
    pub accepted_base: String,
    pub event_base: String,
    pub head: String,
    pub entries: Vec<Entry>,
}

impl Scope {
    pub fn paths(&self) -> Vec<String> {
        self.entries
            .iter()
            .flat_map(|entry| entry.changes.iter().map(|change| change.path.clone()))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    /// Lossless NUL records; newlines, tabs and rename sources remain paths.
    /// Readers reconstruct this exact inventory from its frozen Git identities
    /// and compare all bytes, rather than treating a digest as authority.
    pub fn bytes(&self) -> Vec<u8> {
        let mut fields = vec![
            "ripr-docs-qualification-scope-v1",
            self.protected_main.as_str(),
            self.accepted_base.as_str(),
            self.event_base.as_str(),
            self.head.as_str(),
        ];
        for entry in &self.entries {
            fields.extend(["entry", entry.base.as_str(), entry.head.as_str()]);
            for change in &entry.changes {
                fields.extend(["path", change.status.as_str(), change.path.as_str()]);
            }
        }
        fields.push("complete");
        let mut bytes = Vec::new();
        for field in fields {
            bytes.extend_from_slice(field.as_bytes());
            bytes.push(0);
        }
        bytes
    }
}

fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let output = std::process::Command::new("git")
        .current_dir(root)
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .stdin(std::process::Stdio::null())
        .args(args)
        .output()
        .map_err(|error| format!("docs qualification inventory: cannot run Git: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "docs qualification inventory: Git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(output.stdout)
}

fn text(root: &Path, args: &[&str]) -> Result<String, String> {
    String::from_utf8(git(root, args)?)
        .map_err(|error| format!("docs qualification inventory: non-UTF-8 Git identity: {error}"))
}

fn exact_commit(root: &Path, sha: &str) -> Result<(), String> {
    if sha.len() != 40
        || !sha
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err("docs qualification inventory: a full lowercase commit SHA is required".into());
    }
    let resolved = text(
        root,
        &["rev-parse", "--verify", &format!("{sha}^{{commit}}")],
    )?;
    if resolved.trim() != sha {
        return Err("docs qualification inventory: identity is not the exact commit".into());
    }
    Ok(())
}

fn first_parent(root: &Path, head: &str) -> Result<String, String> {
    let line = text(root, &["rev-list", "--parents", "-n", "1", head])?;
    let mut fields = line.split_whitespace();
    if fields.next() != Some(head) {
        return Err("docs qualification inventory: incomplete commit identity".into());
    }
    fields
        .next()
        .map(str::to_owned)
        .ok_or_else(|| "docs qualification inventory: entry has no first parent".into())
}

fn verify_checkout(root: &Path, head: &str) -> Result<(), String> {
    if text(root, &["rev-parse", "HEAD"])?.trim() != head {
        return Err("docs qualification inventory: checkout differs from the event head".into());
    }
    // Hosted selection describes the committed integration. A changed working
    // tree must not silently borrow that identity; ordinary local use is unset.
    git(root, &["diff", "--quiet", "HEAD", "--"])?;
    if !git(root, &["ls-files", "--others", "--exclude-standard", "-z"])?.is_empty() {
        return Err("docs qualification inventory: checkout has untracked source".into());
    }
    Ok(())
}

fn entry(root: &Path, base: &str, head: &str) -> Result<Entry, String> {
    if first_parent(root, head)? != base {
        return Err("docs qualification inventory: incomplete first-parent entry chain".into());
    }
    let bytes = git(
        root,
        &[
            "diff",
            "--no-renames",
            "--name-status",
            "-z",
            base,
            head,
            "--",
        ],
    )?;
    if !bytes.is_empty() && bytes.last() != Some(&0) {
        return Err("docs qualification inventory: unterminated Git path record".into());
    }
    let mut fields = bytes
        .split_inclusive(|byte| *byte == 0)
        .map(|record| &record[..record.len() - 1]);
    let mut changes = Vec::new();
    while let Some(status) = fields.next() {
        if !matches!(status, b"A" | b"M" | b"D" | b"T") {
            return Err("docs qualification inventory: unexpected Git change status".into());
        }
        let path = fields
            .next()
            .filter(|path| !path.is_empty())
            .ok_or("docs qualification inventory: missing Git path")?;
        changes.push(Change {
            status: String::from_utf8(status.to_vec()).map_err(|error| error.to_string())?,
            path: String::from_utf8(path.to_vec()).map_err(|error| {
                format!("docs qualification inventory: non-UTF-8 path: {error}")
            })?,
        });
    }
    Ok(Entry {
        base: base.to_owned(),
        head: head.to_owned(),
        changes,
    })
}

pub fn capture(root: &Path, protected_main: &str, base: &str, head: &str) -> Result<Scope, String> {
    for sha in [protected_main, base, head] {
        exact_commit(root, sha)?;
    }
    verify_checkout(root, head)?;
    let anchors = text(root, &["merge-base", "--all", protected_main, base])?;
    let anchors: Vec<_> = anchors.split_whitespace().collect();
    let [accepted] = anchors.as_slice() else {
        return Err("docs qualification inventory: accepted ancestry is ambiguous".into());
    };
    // Protected main can advance while a job starts. Its unique common
    // ancestor with the event base is accepted; a provisional event base is not.
    exact_commit(root, accepted)?;
    let prefix = text(
        root,
        &[
            "rev-list",
            "--first-parent",
            "--reverse",
            &format!("{accepted}..{base}"),
        ],
    )?;
    let mut previous = (*accepted).to_owned();
    let mut entries = Vec::new();
    for next in prefix.split_whitespace() {
        entries.push(entry(root, &previous, next)?);
        previous = next.to_owned();
    }
    if previous != base {
        return Err("docs qualification inventory: prefix does not reach the event base".into());
    }
    entries.push(entry(root, base, head)?);
    verify_checkout(root, head)?;
    Ok(Scope {
        protected_main: protected_main.to_owned(),
        accepted_base: (*accepted).to_owned(),
        event_base: base.to_owned(),
        head: head.to_owned(),
        entries,
    })
}

pub fn load(
    root: &Path,
    path: &Path,
    protected_main: &str,
    base: &str,
    head: &str,
) -> Result<Scope, String> {
    let scope = capture(root, protected_main, base, head)?;
    let bytes = std::fs::read(path).map_err(|error| {
        format!(
            "docs qualification inventory: cannot read {}: {error}",
            path.display()
        )
    })?;
    if bytes != scope.bytes() {
        return Err(
            "docs qualification inventory: frozen inventory differs from the exact cohort".into(),
        );
    }
    Ok(scope)
}

fn identity_env(name: &str) -> Result<String, String> {
    std::env::var(name)
        .map_err(|error| format!("docs qualification inventory: {name} is required: {error}"))
}

pub fn load_from_env(root: &Path) -> Result<Option<Scope>, String> {
    let Some(path) = std::env::var_os(FILE_ENV) else {
        return Ok(None);
    };
    load(
        root,
        &PathBuf::from(path),
        &identity_env(PROTECTED_ENV)?,
        &identity_env(BASE_ENV)?,
        &identity_env(HEAD_ENV)?,
    )
    .map(Some)
}

pub fn command(args: &[String]) -> Result<(), String> {
    let [operation] = args else {
        return Err("usage: cargo policy qualification-scope capture|paths".into());
    };
    let root = Path::new(".");
    match operation.as_str() {
        "capture" => {
            let scope = capture(
                root,
                &identity_env(PROTECTED_ENV)?,
                &identity_env(BASE_ENV)?,
                &identity_env(HEAD_ENV)?,
            )?;
            let path = PathBuf::from(identity_env(FILE_ENV)?);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            std::fs::write(&path, scope.bytes()).map_err(|error| error.to_string())?;
            println!(
                "Docs qualification inventory: protected={}, accepted={}, event_base={}, head={}, entries={}, paths={}",
                scope.protected_main,
                scope.accepted_base,
                scope.event_base,
                scope.head,
                scope.entries.len(),
                scope.paths().len()
            );
            Ok(())
        }
        "paths" => {
            let scope = load_from_env(root)?
                .ok_or("docs qualification inventory: a frozen inventory is required")?;
            let mut output = std::io::stdout().lock();
            for path in scope.paths() {
                output
                    .write_all(path.as_bytes())
                    .map_err(|error| error.to_string())?;
                output.write_all(&[0]).map_err(|error| error.to_string())?;
            }
            Ok(())
        }
        _ => Err("usage: cargo policy qualification-scope capture|paths".into()),
    }
}

#[cfg(test)]
#[path = "qualification_scope_tests.rs"]
mod tests;
