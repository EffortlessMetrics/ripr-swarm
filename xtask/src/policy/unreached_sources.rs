//! Gate against `.rs` source files that no module tree reaches (#17737).
//!
//! A file under a crate `src/` directory that no `mod x;`, `#[path = ".."]`
//! (including inside `cfg_attr`) or `include!("..")` reaches from the crate
//! target roots (`lib.rs`, `main.rs`, `bin/*.rs`, `bin/*/main.rs`, ..) is never compiled:
//! its tests never run and it cannot fail a build. Cargo and rustc are silent
//! about such a file, so this check walks the declarations itself.
//!
//! Scanned: files under `src/` of `crates/<name>`, `xtask` and
//! `tools/repo-policy`. Targets outside `src/` (`build.rs`, `examples/`,
//! `tests/`, `benches/`) are roots too, because they may pull `src/` files in
//! with `#[path]`, including across packages. Files
//! that are intentionally kept out of every module tree are listed with a
//! reason in `policy/unreached-sources.txt` (`path|reason`); an allowlist
//! entry that is reached, or names a file that is not tracked, is itself a
//! violation so the list only shrinks.
//!
//! The tracked file set comes from `git ls-files`, so an untracked orphan is
//! invisible until it is added. A file reached through `#[path]` or `include!`
//! is treated as mod-rs-like: its own `mod` declarations resolve beside it,
//! not under a stem directory.
//!
//! Limits: `mod` declarations produced by macros or `cfg` evaluation are not
//! modelled (every `cfg` arm counts as reaching), and `include!` is followed
//! only with a plain string-literal path.

use std::collections::{BTreeMap, BTreeSet};

use ra_ap_syntax::ast::{self, HasAttrs, HasName};
use ra_ap_syntax::{AstNode, Edition, SourceFile, SyntaxKind};

const ALLOWLIST_PATH: &str = "policy/unreached-sources.txt";

/// The package directory (`crates/<name>`, `xtask`, `tools/repo-policy`) a
/// tracked path belongs to, with the path relative to it.
fn split_package(path: &str) -> Option<(String, String)> {
    if !path.ends_with(".rs") {
        return None;
    }
    let parts: Vec<&str> = path.split('/').collect();
    let depth = match parts.as_slice() {
        ["crates", _, _, ..] => 2,
        ["xtask", _, ..] => 1,
        ["tools", "repo-policy", _, ..] => 2,
        _ => return None,
    };
    let (package, rest) = (parts.get(..depth)?, parts.get(depth..)?);
    Some((package.join("/"), rest.join("/")))
}

/// Scanned files live under a package `src/`.
fn is_scanned(path: &str) -> bool {
    split_package(path).is_some_and(|(_, rel)| rel.starts_with("src/"))
}

/// Cargo target roots: `src/lib.rs`, `src/main.rs`, `src/bin/*.rs`,
/// `src/bin/*/main.rs`, `build.rs` and the auto-discovered `examples/`,
/// `tests/` and `benches/` targets (a bare file or `<dir>/main.rs`). Targets
/// outside `src/` matter because they may pull `src/` files in with `#[path]`.
fn is_crate_root(path: &str) -> bool {
    let Some((_, rel)) = split_package(path) else {
        return false;
    };
    let parts: Vec<&str> = rel.split('/').collect();
    matches!(
        parts.as_slice(),
        ["build.rs"]
            | ["src", "lib.rs"]
            | ["src", "main.rs"]
            | ["src", "bin", _]
            | ["src", "bin", _, "main.rs"]
            | ["examples" | "tests" | "benches", _]
            | ["examples" | "tests" | "benches", _, "main.rs"]
    )
}

fn parent_dir(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

fn join(dir: &str, rel: &str) -> String {
    let mut parts: Vec<&str> = if dir.is_empty() {
        Vec::new()
    } else {
        dir.split('/').collect()
    };
    for piece in rel.split('/') {
        match piece {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

/// Whether `attr` is a `cfg_attr(..)`, whose `path` applies only conditionally.
fn is_cfg_attr(attr: &ast::Attr) -> bool {
    attr.syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .any(|token| token.text() == "cfg_attr")
}

/// Every string given to `path = ".."`, directly or inside `cfg_attr(..)`.
fn attr_paths(attr: &ast::Attr) -> Vec<String> {
    let tokens: Vec<_> = attr
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .collect();
    let is_cfg_attr = is_cfg_attr(attr);
    let mut paths = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        if token.kind() != SyntaxKind::IDENT || token.text() != "path" {
            continue;
        }
        let (Some(eq), Some(value)) = (tokens.get(index + 1), tokens.get(index + 2)) else {
            continue;
        };
        if eq.kind() != SyntaxKind::EQ || value.kind() != SyntaxKind::STRING {
            continue;
        }
        // Outside `cfg_attr` only the attribute's own name counts.
        if !is_cfg_attr && index != 2 && index != 3 {
            continue;
        }
        if let Some(text) = unquote(value.text()) {
            paths.push(text);
        }
    }
    paths
}

fn unquote(literal: &str) -> Option<String> {
    let inner = literal.strip_prefix('"')?.strip_suffix('"')?;
    if inner.contains('\\') {
        return None;
    }
    Some(inner.to_string())
}

/// Files that `source` (at `path`) reaches directly. `mod_rs_like` is true
/// for crate roots, `mod.rs` and files loaded through `#[path]`, whose child
/// modules live beside the file rather than under its stem directory.
fn declared_children(path: &str, mod_rs_like: bool, source: &str) -> Vec<(String, bool)> {
    let tree = SourceFile::parse(source, Edition::CURRENT).tree();
    let file_dir = parent_dir(path).to_string();
    let base_dir = if mod_rs_like {
        file_dir.clone()
    } else {
        let stem = path
            .rsplit('/')
            .next()
            .and_then(|name| name.strip_suffix(".rs"))
            .unwrap_or("");
        join(&file_dir, stem)
    };
    let mut children = Vec::new();
    for module in tree.syntax().descendants().filter_map(ast::Module::cast) {
        if module.item_list().is_some() {
            continue;
        }
        let Some(name) = module.name().map(|name| name.text().to_string()) else {
            continue;
        };
        let name = name.trim_start_matches("r#").to_string();
        // Directory contributed by enclosing inline modules.
        let mut inline: Vec<String> = module
            .syntax()
            .ancestors()
            .skip(1)
            .filter_map(ast::Module::cast)
            .filter_map(|outer| outer.name().map(|n| n.text().to_string()))
            .collect();
        inline.reverse();
        let nested = !inline.is_empty();
        let inline_dir = join(&base_dir, &inline.join("/"));
        let mut explicit = Vec::new();
        let mut unconditional_path = false;
        for attr in module.attrs() {
            let paths = attr_paths(&attr);
            if !paths.is_empty() && !is_cfg_attr(&attr) {
                unconditional_path = true;
            }
            explicit.extend(paths);
        }
        // A `cfg_attr` path applies only when its predicate holds; otherwise
        // the default file compiles, so both stay reachable. Complementary
        // `cfg_attr` pairs keep a dead default reached too: this gate may
        // miss such an orphan but never fails on a file that compiles.
        if !unconditional_path {
            children.push((join(&inline_dir, &format!("{name}.rs")), false));
            children.push((join(&inline_dir, &format!("{name}/mod.rs")), true));
        }
        let dir = if nested { &inline_dir } else { &file_dir };
        for rel in explicit {
            children.push((join(dir, &rel), true));
        }
    }
    for call in tree.syntax().descendants().filter_map(ast::MacroCall::cast) {
        if call.path().is_none_or(|p| p.syntax().text() != "include") {
            continue;
        }
        let Some(tt) = call.token_tree() else {
            continue;
        };
        let strings: Vec<_> = tt
            .syntax()
            .children_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| token.kind() == SyntaxKind::STRING)
            .collect();
        if let [only] = strings.as_slice()
            && let Some(rel) = unquote(only.text())
        {
            children.push((join(&file_dir, &rel), true));
        }
    }
    children
}

/// Scanned files (tracked, under a package `src/`) that no module tree
/// reaches from any target root, sorted. `read` returns a file's text.
pub(crate) fn unreached_files(
    files: &[String],
    read: &dyn Fn(&str) -> Result<String, String>,
) -> Result<Vec<String>, String> {
    let scanned: Vec<&String> = files.iter().filter(|file| is_scanned(file)).collect();
    if scanned.is_empty() {
        return Err(
            "unreached-source check scanned zero files; zero subjects is not a pass".to_string(),
        );
    }
    let known: BTreeSet<&str> = files.iter().map(String::as_str).collect();
    let mut reached: BTreeSet<String> = BTreeSet::new();
    let mut queue: Vec<(String, bool)> = files
        .iter()
        .filter(|file| is_crate_root(file))
        .map(|file| (file.clone(), true))
        .collect();
    while let Some((path, mod_rs_like)) = queue.pop() {
        if !known.contains(path.as_str()) || !reached.insert(path.clone()) {
            continue;
        }
        let text = read(&path)?;
        queue.extend(declared_children(&path, mod_rs_like, &text));
    }
    let mut unreached: Vec<String> = scanned
        .into_iter()
        .filter(|file| !reached.contains(*file))
        .cloned()
        .collect();
    unreached.sort();
    Ok(unreached)
}

/// Parse `path|reason` lines; blank lines and `#` comments are skipped.
fn parse_allowlist(text: &str) -> Result<BTreeMap<String, String>, String> {
    let mut allowed = BTreeMap::new();
    for (index, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((path, reason)) = trimmed.split_once('|') else {
            return Err(format!(
                "{ALLOWLIST_PATH}:{} expected `path|reason`; add a reason after a `|`",
                index + 1
            ));
        };
        let (path, reason) = (path.trim(), reason.trim());
        if path.is_empty() || reason.is_empty() {
            return Err(format!(
                "{ALLOWLIST_PATH}:{} needs a non-empty path and reason",
                index + 1
            ));
        }
        if allowed
            .insert(path.to_string(), reason.to_string())
            .is_some()
        {
            return Err(format!("{ALLOWLIST_PATH}: duplicate entry `{path}`"));
        }
    }
    Ok(allowed)
}

pub(crate) fn report(
    unreached: &[String],
    allowed: &BTreeMap<String, String>,
    tracked: &BTreeSet<&str>,
) -> Vec<String> {
    let mut violations = Vec::new();
    for file in unreached {
        if !allowed.contains_key(file) {
            violations.push(format!(
                "{file} is not reached by any `mod`, `#[path]` or `include!` from its crate roots, so it never compiles and its tests never run\n  reason: #17737: declare it (`mod name;` or `#[cfg(test)] mod name;`) in the parent module, delete it, or list it in {ALLOWLIST_PATH} with a reason"
            ));
        }
    }
    for path in allowed.keys() {
        if !tracked.contains(path.as_str()) {
            violations.push(format!(
                "{ALLOWLIST_PATH} lists {path} which is not a tracked file\n  reason: remove the stale entry so the allowlist only shrinks"
            ));
        } else if !unreached.contains(path) {
            violations.push(format!(
                "{ALLOWLIST_PATH} lists {path} but a module tree now reaches it\n  reason: remove the entry so the allowlist only shrinks"
            ));
        }
    }
    violations
}

/// Violations for the tracked file set, for `check-workspace-shape`.
pub(crate) fn violations(files: &[String]) -> Result<Vec<String>, String> {
    let read = |path: &str| crate::read_text_lossy(std::path::Path::new(path));
    let allowlist = read(ALLOWLIST_PATH)?;
    violations_with(files, &read, &allowlist)
}

fn violations_with(
    files: &[String],
    read: &dyn Fn(&str) -> Result<String, String>,
    allowlist_text: &str,
) -> Result<Vec<String>, String> {
    let unreached = unreached_files(files, read)?;
    let allowed = parse_allowlist(allowlist_text)?;
    let tracked: BTreeSet<&str> = files.iter().map(String::as_str).collect();
    Ok(report(&unreached, &allowed, &tracked))
}

#[cfg(test)]
#[path = "unreached_sources_tests.rs"]
mod tests;
