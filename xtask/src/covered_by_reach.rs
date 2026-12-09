//! Which workspace packages a local change set can reach, for the
//! `covered_by` enumeration in local `precommit` (RIPR-SPEC-0280 Rule 9,
//! #14201).
//!
//! A test-valued `covered_by` selector `cargo test -p <package> ...` lists
//! test names. Those names come from the files the package compiles: the
//! files under its own directory, plus any file it pulls in from elsewhere
//! with `#[path = ".."]` or `include!("..")`. When no changed path lies in any
//! of those places, and no manifest, lockfile, workspace-wide Rust control
//! file or `policy/` path changed (the caller checks those), the listing is
//! the merge base's, which hosted qualification already enumerated.
//!
//! The reach over-approximates: a pulled-in file that may declare an
//! out-of-line child module brings in its whole directory, whose files are
//! scanned in turn, and a `#[path]` written inside inline modules counts from
//! every nesting depth. A file that cannot be read, an `include!`/`#[path]`
//! whose argument is not a plain string literal, or a manifest target path
//! that leaves the package makes its package reached. Over-reaching only
//! costs a build; it never skips a listing that could have changed. The
//! caller also refuses to skip anything when a manifest changes or a changed
//! file can export a macro (another package's tests could expand it).

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

/// One workspace package: its name and its directory relative to the
/// repository root (`""` for a package at the root).
pub(crate) struct ReachPackage<'a> {
    pub(crate) name: &'a str,
    pub(crate) relative_root: &'a str,
}

/// Names of the packages that no path in `changed` can reach, sorted. Empty
/// when a reached package's library may `#[macro_export]` a macro (any of
/// its files outside `tests`, `benches` and `examples`), or a change lies inside
/// a package that cannot be read. Every
/// path in `changed` is relative to `root` with `/` separators, and must
/// include the old path of a rename.
pub(crate) fn unreached_packages(
    root: &Path,
    changed: &[String],
    packages: &[ReachPackage<'_>],
) -> Vec<String> {
    let mut unreached = Vec::new();
    for package in packages {
        let mut places = vec![package.relative_root.to_string()];
        let Some((directories, exports_macro)) = external_reach(root, package.relative_root) else {
            // Unreadable: reached, so never skipped. A change inside it may
            // touch a macro the scan could not see: skip nothing.
            if changed
                .iter()
                .any(|path| is_under(path, package.relative_root))
            {
                return Vec::new();
            }
            continue;
        };
        places.extend(directories);
        let reached = changed
            .iter()
            .any(|path| places.iter().any(|place| is_under(path, place)));
        if !reached {
            unreached.push(package.name.to_string());
        } else if exports_macro {
            // A reached package whose library may export a macro can change
            // its dependents' test names, whichever of its files changed:
            // skip nothing.
            return Vec::new();
        }
    }
    unreached.sort();
    unreached
}

/// Whether `path` is `place` or lies under it. The empty place (the
/// repository root) holds every path.
fn is_under(path: &str, place: &str) -> bool {
    place.is_empty()
        || path == place
        || path
            .strip_prefix(place)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// Paths outside `package_root` that the package's Rust files pull in,
/// relative to the repository root: each pulled-in file (every place a
/// `#[path]` or `include!` may resolve to, existing or not), and the directory
/// of a pulled-in file that declares out-of-line child modules. Followed
/// transitively through the files
/// they reach. `None` when a file cannot be read: the package is then treated
/// as reached.
fn external_reach(root: &Path, package_root: &str) -> Option<(BTreeSet<String>, bool)> {
    let manifest = std::fs::read_to_string(root.join(package_root).join("Cargo.toml")).ok()?;
    if manifest_targets_leave_package(&manifest) {
        return None;
    }
    let mut files = Vec::new();
    collect_rust_files(&root.join(package_root), &mut files)?;
    let mut directories = BTreeSet::new();
    let mut seen = BTreeSet::new();
    let mut exports_macro = false;
    while let Some(file) = files.pop() {
        if !seen.insert(file.clone()) {
            continue;
        }
        let text = std::fs::read_to_string(&file).ok()?;
        let relative_file = file.strip_prefix(root).ok()?;
        // Only a library can export a `macro_rules!` macro to another
        // package (procedural-macro crates are refused by the caller), so
        // the package's own `tests`, `benches` and `examples` (and fixture
        // data under them) do not count.
        let own_non_library = ["tests", "benches", "examples"].iter().any(|directory| {
            let place = if package_root.is_empty() {
                (*directory).to_string()
            } else {
                format!("{package_root}/{directory}")
            };
            slash_path(relative_file).is_some_and(|path| is_under(&path, &place))
        });
        if !own_non_library {
            exports_macro |= attribute_names_any(&text, &["macro_export"]);
        }
        // A file outside the package that declares an out-of-line child
        // module compiles files beside it: its whole directory counts, and
        // every Rust file there is scanned in turn.
        if !is_under(&slash_path(relative_file)?, package_root) && declares_child_module(&text) {
            let directory = relative_file.parent()?;
            if directories.insert(slash_path(directory)?) {
                collect_rust_files(&root.join(directory), &mut files)?;
            }
        }
        for (target, splices_code) in included_paths(&text)? {
            for candidate in candidate_targets(relative_file, &target) {
                let Some(target_text) = slash_path(&candidate) else {
                    continue;
                };
                if is_under(&target_text, package_root) {
                    continue;
                }
                directories.insert(target_text);
                // Included data is a place, not code to scan.
                let absolute = root.join(&candidate);
                if splices_code && absolute.is_file() {
                    files.push(absolute);
                }
            }
        }
    }
    Some((directories, exports_macro))
}

/// Whether the manifest may name a target or build-script path outside the
/// package directory. Read as raw lines, without parsing quotes: every line
/// outside a dependency, `patch`, `replace` or `metadata` table that holds
/// `..` or a backslash counts, whatever its key or shape, and so does one
/// naming `path =` or `build =` (quoted or not) with an absolute or
/// drive-prefixed value (`include` globs such as `"/README.md"` are anchored,
/// not absolute). Over-reading only costs a
/// build.
fn manifest_targets_leave_package(manifest: &str) -> bool {
    let mut in_dependencies = false;
    for line in manifest.lines() {
        let compact: String = line.chars().filter(|c| !c.is_whitespace()).collect();
        if compact.starts_with('[') {
            let header = compact.split(']').next().unwrap_or_default();
            in_dependencies = header.contains("dependencies")
                || header.starts_with("[patch")
                || header.starts_with("[replace")
                || header.starts_with("[package.metadata")
                || header.starts_with("[workspace.metadata");
            continue;
        }
        if in_dependencies {
            continue;
        }
        let unquoted: String = compact
            .chars()
            .filter(|c| !matches!(c, '"' | '\''))
            .collect();
        let names_path = unquoted.contains("path=") || unquoted.contains("build=");
        if unquoted.contains("..")
            || unquoted.contains('\\')
            || (names_path && (unquoted.contains("=/") || unquoted.contains(':')))
        {
            return true;
        }
    }
    false
}

/// Every `.rs` file under `directory`, skipping a `target` or hidden
/// directory directly inside it (a build or tool directory at the package
/// root). `None` when a directory cannot be read or holds a symbolic link,
/// which Cargo would follow and this scan does not.
fn collect_rust_files(directory: &Path, files: &mut Vec<PathBuf>) -> Option<()> {
    collect_rust_files_below(directory, files, true)
}

fn collect_rust_files_below(directory: &Path, files: &mut Vec<PathBuf>, top: bool) -> Option<()> {
    for entry in std::fs::read_dir(directory).ok()? {
        let entry = entry.ok()?;
        let path = entry.path();
        let file_type = entry.file_type().ok()?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if file_type.is_symlink() {
            return None;
        }
        if file_type.is_dir() {
            if top && (name == "target" || name.starts_with('.')) {
                continue;
            }
            collect_rust_files_below(&path, files, false)?;
        } else if file_type.is_file() && name.ends_with(".rs") {
            files.push(path);
        }
    }
    Some(())
}

/// The string arguments of `#[path = ".."]`, `#[cfg_attr(.., path = "..")]`,
/// `include!("..")`, `include_str!("..")` and `include_bytes!("..")` in the
/// Rust code of `text` (a macro may turn included data into test names),
/// each with whether it splices in code (`#[path]`, `include!`) rather than
/// data; comments and the contents
/// of string and character literals are not code. `None` when one of those
/// forms has any other argument (`include!(concat!(..))`, a macro
/// metavariable, an escaped literal): the caller then treats the package as
/// reached.
fn included_paths(text: &str) -> Option<Vec<(String, bool)>> {
    let tokens = tokens(text);
    let mut paths = Vec::new();
    let mut index = 0;
    while index < tokens.len() {
        match &tokens[index] {
            Token::Punct('#') if tokens.get(index + 1) == Some(&Token::Punct('[')) => {
                match tokens.get(index + 2) {
                    Some(Token::Ident(name)) if name == "path" => {
                        paths.push((assigned_literal(&tokens, index + 3)?, true));
                    }
                    Some(Token::Ident(name)) if name == "cfg_attr" => {
                        let mut depth = 0usize;
                        let mut inner = index + 3;
                        while let Some(token) = tokens.get(inner) {
                            match token {
                                Token::Punct('(' | '[' | '{') => depth += 1,
                                Token::Punct(')' | ']' | '}') => {
                                    depth = depth.saturating_sub(1);
                                    if depth == 0 {
                                        break;
                                    }
                                }
                                Token::Ident(name) if name == "path" => {
                                    paths.push((assigned_literal(&tokens, inner + 1)?, true));
                                }
                                _ => {}
                            }
                            inner += 1;
                        }
                    }
                    _ => {}
                }
            }
            Token::Ident(name)
                if matches!(name.as_str(), "include" | "include_str" | "include_bytes")
                    && tokens.get(index + 1) == Some(&Token::Punct('!')) =>
            {
                let opens = matches!(tokens.get(index + 2), Some(Token::Punct('(' | '[' | '{')));
                let closes = matches!(tokens.get(index + 4), Some(Token::Punct(')' | ']' | '}')));
                match tokens.get(index + 3) {
                    Some(Token::Str(Some(value))) if opens && closes => {
                        paths.push((value.clone(), name == "include"));
                    }
                    // Data read through a computed path cannot name tests
                    // unless a macro turns it into code; only `include!`
                    // splices code, so only it is opaque.
                    _ if name != "include" => {}
                    _ => return None,
                }
            }
            _ => {}
        }
        index += 1;
    }
    Some(paths)
}

/// Whether the Rust code of `text` may declare an out-of-line module: any
/// `mod` not followed by a name and `{` (`mod x;`, or `mod $name;` in a macro).
fn declares_child_module(text: &str) -> bool {
    let tokens = tokens(text);
    tokens.iter().enumerate().any(|(index, token)| {
        matches!(token, Token::Ident(keyword) if keyword == "mod")
            && !matches!(
                (tokens.get(index + 1), tokens.get(index + 2)),
                (Some(Token::Ident(_)), Some(Token::Punct('{')))
            )
    })
}

/// The plain string literal after `=` at `index`, or `None`.
fn assigned_literal(tokens: &[Token], index: usize) -> Option<String> {
    match (tokens.get(index), tokens.get(index + 1)) {
        (Some(Token::Punct('=')), Some(Token::Str(Some(value)))) => Some(value.clone()),
        _ => None,
    }
}

/// Whether the Rust code of `text` can define a macro another package uses:
/// an attribute (`#[..]`, `#![..]`, including inside `cfg_attr`) naming
/// `macro_export` or a procedural-macro kind. Such a file can change the test
/// names of every package that depends on its own.
pub(crate) fn defines_exported_macro(text: &str) -> bool {
    attribute_names_any(
        text,
        &[
            "macro_export",
            "proc_macro",
            "proc_macro_attribute",
            "proc_macro_derive",
        ],
    )
}

/// Whether an attribute in the Rust code of `text` names any of `names`.
fn attribute_names_any(text: &str, names: &[&str]) -> bool {
    let tokens = tokens(text);
    let mut index = 0;
    while index < tokens.len() {
        let opens = tokens.get(index) == Some(&Token::Punct('#'))
            && (tokens.get(index + 1) == Some(&Token::Punct('['))
                || (tokens.get(index + 1) == Some(&Token::Punct('!'))
                    && tokens.get(index + 2) == Some(&Token::Punct('['))));
        if opens {
            let mut depth = 0usize;
            let mut inner = index + 1;
            while let Some(token) = tokens.get(inner) {
                match token {
                    Token::Punct('(' | '[' | '{') => depth += 1,
                    Token::Punct(')' | ']' | '}') => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            break;
                        }
                    }
                    Token::Ident(name) if names.contains(&name.as_str()) => {
                        return true;
                    }
                    _ => {}
                }
                inner += 1;
            }
            index = inner;
        }
        index += 1;
    }
    false
}

#[derive(Debug, PartialEq)]
enum Token {
    Ident(String),
    Punct(char),
    /// A string literal: its value when it is a plain or raw string without
    /// escapes, `None` for a byte or C string or one holding an escape.
    Str(Option<String>),
    /// A number, character literal or lifetime.
    Other,
}

/// A small Rust lexer: enough to tell code from comments and literals.
fn tokens(text: &str) -> Vec<Token> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0;
    while let Some(&current) = chars.get(index) {
        let next = chars.get(index + 1).copied();
        if current.is_whitespace() {
            index += 1;
        } else if current == '/' && next == Some('/') {
            while chars.get(index).is_some_and(|&c| c != '\n') {
                index += 1;
            }
        } else if current == '/' && next == Some('*') {
            let mut depth = 0usize;
            while index < chars.len() {
                if chars[index] == '/' && chars.get(index + 1) == Some(&'*') {
                    depth += 1;
                    index += 2;
                } else if chars[index] == '*' && chars.get(index + 1) == Some(&'/') {
                    depth -= 1;
                    index += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    index += 1;
                }
            }
        } else if current == '"' {
            let (value, end) = quoted(&chars, index + 1);
            tokens.push(Token::Str(value));
            index = end;
        } else if current == '\'' {
            index = quote_or_lifetime_end(&chars, index);
            tokens.push(Token::Other);
        } else if current.is_alphanumeric() || current == '_' {
            let start = index;
            while chars
                .get(index)
                .is_some_and(|&c| c.is_alphanumeric() || c == '_')
            {
                index += 1;
            }
            let word: String = chars[start..index].iter().collect();
            let prefix = matches!(word.as_str(), "r" | "b" | "br" | "c" | "cr");
            let raw = word.ends_with('r');
            match chars.get(index) {
                Some('"') if prefix => {
                    let (value, end) = if raw {
                        raw_quoted(&chars, index + 1, 0)
                    } else {
                        quoted(&chars, index + 1)
                    };
                    tokens.push(Token::Str(if word == "r" { value } else { None }));
                    index = end;
                }
                Some('#') if prefix && raw => {
                    let mut hashes = 0;
                    while chars.get(index + hashes) == Some(&'#') {
                        hashes += 1;
                    }
                    if chars.get(index + hashes) == Some(&'"') {
                        let (value, end) = raw_quoted(&chars, index + hashes + 1, hashes);
                        tokens.push(Token::Str(if word == "r" { value } else { None }));
                        index = end;
                    } else if word == "r" {
                        // A raw identifier `r#name`.
                        let start = index + 1;
                        index = start;
                        while chars
                            .get(index)
                            .is_some_and(|&c| c.is_alphanumeric() || c == '_')
                        {
                            index += 1;
                        }
                        tokens.push(Token::Ident(chars[start..index].iter().collect()));
                    } else {
                        tokens.push(Token::Ident(word));
                    }
                }
                _ if current.is_ascii_digit() => tokens.push(Token::Other),
                _ => tokens.push(Token::Ident(word)),
            }
        } else {
            tokens.push(Token::Punct(current));
            index += 1;
        }
    }
    tokens
}

/// The value of a `"`-quoted literal whose body starts at `start`, and the
/// index after its closing quote. The value is `None` when it holds an escape.
fn quoted(chars: &[char], start: usize) -> (Option<String>, usize) {
    let mut index = start;
    let mut escaped = false;
    while let Some(&current) = chars.get(index) {
        match current {
            '\\' => {
                escaped = true;
                index += 2;
            }
            '"' => {
                let value: String = chars[start..index].iter().collect();
                return ((!escaped).then_some(value), index + 1);
            }
            _ => index += 1,
        }
    }
    (None, chars.len())
}

/// The value of a raw literal closed by `"` and `hashes` `#`s.
fn raw_quoted(chars: &[char], start: usize, hashes: usize) -> (Option<String>, usize) {
    let mut index = start;
    while index < chars.len() {
        if chars[index] == '"' && (1..=hashes).all(|offset| chars.get(index + offset) == Some(&'#'))
        {
            let value: String = chars[start..index].iter().collect();
            return (Some(value), index + 1 + hashes);
        }
        index += 1;
    }
    (None, chars.len())
}

/// The index after a character literal or a lifetime starting at `start`.
fn quote_or_lifetime_end(chars: &[char], start: usize) -> usize {
    match (chars.get(start + 1), chars.get(start + 2)) {
        (Some('\\'), _) => {
            let mut index = start + 2;
            while chars.get(index).is_some_and(|&c| c != '\'') {
                index += 1;
            }
            // The escaped character itself may be a quote: `'\''`.
            if chars.get(start + 2) == Some(&'\'') && chars.get(start + 3) == Some(&'\'') {
                index = start + 3;
            }
            index + 1
        }
        (Some(_), Some('\'')) => start + 3,
        _ => {
            let mut index = start + 1;
            while chars
                .get(index)
                .is_some_and(|&c| c.is_alphanumeric() || c == '_')
            {
                index += 1;
            }
            index
        }
    }
}

/// Where `target`, written in `file`, can point, relative to the repository
/// root: beside the file, under the directory named after the file (a module
/// declared inside a non-`mod.rs` file), and from inline modules nested any
/// depth below either, whose unknown names each cancel one leading `..`. A
/// candidate that leaves the repository is left out.
fn candidate_targets(file: &Path, target: &str) -> Vec<PathBuf> {
    let Some(directory) = file.parent() else {
        return Vec::new();
    };
    let mut bases = vec![directory.to_path_buf()];
    if let Some(stem) = file.file_stem() {
        bases.push(directory.join(stem));
    }
    let mut targets = vec![target];
    let mut rest = target;
    while let Some(shorter) = rest.strip_prefix("../") {
        targets.push(shorter);
        rest = shorter;
    }
    bases
        .iter()
        .flat_map(|base| targets.iter().map(move |target| base.join(target)))
        .filter_map(|path| normalize(&path))
        .collect()
}

/// `path` with `.` and `..` folded, or `None` when it climbs above the
/// repository root or is absolute.
fn normalize(path: &Path) -> Option<PathBuf> {
    let mut parts: Vec<&std::ffi::OsStr> = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => parts.push(part),
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(parts.iter().collect())
}

/// `path` as a `/`-separated string, or `None` when it is not valid UTF-8.
fn slash_path(path: &Path) -> Option<String> {
    let parts = path
        .components()
        .map(|component| component.as_os_str().to_str())
        .collect::<Option<Vec<_>>>()?;
    Some(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::{
        ReachPackage, declares_child_module, defines_exported_macro, included_paths,
        manifest_targets_leave_package, unreached_packages,
    };
    use std::path::{Path, PathBuf};

    struct Tree(PathBuf);

    impl Tree {
        fn new(label: &str) -> Result<Self, String> {
            let path = std::env::temp_dir().join(format!(
                "ripr-covered-by-reach-{label}-{}",
                std::process::id()
            ));
            if path.exists() {
                std::fs::remove_dir_all(&path).map_err(|error| error.to_string())?;
            }
            let tree = Self(path);
            for package in ["crates/a", "crates/b", "tool"] {
                tree.write(
                    &format!("{package}/Cargo.toml"),
                    "[package]\nname = \"p\"\n\n[dependencies]\nother = { path = \"../other\" }\n",
                )?;
            }
            Ok(tree)
        }

        fn write(&self, relative: &str, contents: &str) -> Result<(), String> {
            let path = self.0.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            std::fs::write(path, contents).map_err(|error| error.to_string())
        }

        fn root(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            if let Err(error) = std::fs::remove_dir_all(&self.0) {
                eprintln!("temporary tree not removed: {error}");
            }
        }
    }

    const PACKAGES: [ReachPackage<'static>; 3] = [
        ReachPackage {
            name: "a",
            relative_root: "crates/a",
        },
        ReachPackage {
            name: "b",
            relative_root: "crates/b",
        },
        ReachPackage {
            name: "tool",
            relative_root: "tool",
        },
    ];

    /// `b` compiles `crates/a/src/shared/common.rs` through `#[path]`, and
    /// that file pulls in `support/extra.rs` with `include!`. `tool` reaches
    /// nothing outside its own directory.
    fn tree(label: &str) -> Result<Tree, String> {
        let tree = Tree::new(label)?;
        tree.write("crates/a/src/lib.rs", "pub mod shared;\npub mod other;\n")?;
        tree.write("crates/a/src/other.rs", "pub fn other() {}\n")?;
        tree.write(
            "crates/a/src/shared/common.rs",
            "include!(\"../../../../support/extra.rs\");\n",
        )?;
        tree.write("support/extra.rs", "#[test]\nfn extra() {}\n")?;
        tree.write(
            "crates/b/src/main.rs",
            "#[path = \"../../a/src/shared/common.rs\"]\nmod common;\nfn main() {}\n",
        )?;
        tree.write(
            "tool/src/lib.rs",
            "const FIXTURE: &str = \"#[path = \\\"../../../../anything.rs\\\"] mod x;\";\n",
        )?;
        Ok(tree)
    }

    fn unreached(tree: &Tree, changed: &[&str]) -> Vec<String> {
        let changed = changed
            .iter()
            .map(|path| path.to_string())
            .collect::<Vec<_>>();
        unreached_packages(tree.root(), &changed, &PACKAGES)
    }

    #[test]
    fn a_change_reaches_its_own_package_and_every_package_that_compiles_it() -> Result<(), String> {
        let tree = tree("own")?;
        let cases: [(&[&str], &[&str]); 7] = [
            // Inside `a` only: `b` and `tool` cannot list differently.
            (&["crates/a/src/other.rs"], &["b", "tool"]),
            (&["crates/a/tests/it.rs"], &["b", "tool"]),
            // `b` compiles a file in this directory through `#[path]`.
            (&["crates/a/src/shared/common.rs"], &["tool"]),
            // `common.rs` declares no child module, so its siblings are
            // compiled only by `a`.
            (&["crates/a/src/shared/sibling.rs"], &["b", "tool"]),
            // `a` includes this file itself; `b` reaches it transitively
            // through the `#[path]` file that includes it.
            (&["support/extra.rs"], &["tool"]),
            // A path outside every package and its reach reaches nothing.
            (&["docs/guide.md"], &["a", "b", "tool"]),
            (&["tool/src/lib.rs", "crates/b/src/main.rs"], &["a"]),
        ];
        for (changed, expected) in cases {
            let observed = unreached(&tree, changed);
            if observed != expected {
                return Err(format!(
                    "{changed:?}: unreached {observed:?}, expected {expected:?}"
                ));
            }
        }
        Ok(())
    }

    /// A package at the repository root holds every path; an unreadable
    /// package is reached rather than skipped.
    #[test]
    fn a_root_package_or_an_unreadable_package_is_always_reached() -> Result<(), String> {
        let tree = tree("root")?;
        let packages = [
            ReachPackage {
                name: "root",
                relative_root: "",
            },
            ReachPackage {
                name: "missing",
                relative_root: "crates/missing",
            },
        ];
        let observed = unreached_packages(tree.root(), &["docs/guide.md".to_string()], &packages);
        if !observed.is_empty() {
            return Err(format!("unreached {observed:?}, expected none"));
        }
        Ok(())
    }

    #[test]
    fn included_paths_reads_path_attributes_and_include_macros_only() {
        let text = concat!(
            "#[path = \"../x/a.rs\"]\nmod a;\n",
            "#[path=\"b.rs\"] mod b;\n",
            "std::include!(\"gen/c.rs\");\n",
            "#[path = r\"raw/d.rs\"] mod d;\n",
            "#[path = r#\"hashed/e.rs\"#] mod e;\n",
            "#[cfg_attr(unix, path = \"unix/f.rs\")] mod f;\n",
            "include_str!(\"data.txt\");\n",
            "include_bytes!(concat!(env!(\"OUT_DIR\"), \"/blob\"));\n",
            "#[pathological]\n",
            "let path = \"not/an/attribute.rs\";\n",
            "// #[path = \"../commented.rs\"]\n",
            "/* include!(concat!(\"nested\")) /* deeper */ */\n",
            "/// Mentions `include!(concat!(..))` and `#[path]` in a doc comment.\n",
            "const S: &str = \"#[path = \\\"../../g.rs\\\"] include!(x)\";\n",
            "const R: &str = r#\"#[path = \"../../h.rs\"]\"#;\n",
            "fn life<'a>(c: char) -> bool { c == '\"' || c == '\\'' }\n",
            "#[path = \"after/i.rs\"] mod i;\n",
        );
        assert_eq!(
            included_paths(text),
            Some(
                [
                    ("../x/a.rs", true),
                    ("b.rs", true),
                    ("gen/c.rs", true),
                    ("raw/d.rs", true),
                    ("hashed/e.rs", true),
                    ("unix/f.rs", true),
                    ("data.txt", false),
                    ("after/i.rs", true)
                ]
                .map(|(path, code)| (path.to_string(), code))
                .to_vec()
            )
        );
    }

    /// An argument the scan cannot read makes the whole file opaque.
    #[test]
    fn an_unreadable_include_or_path_argument_is_opaque() {
        for text in [
            "include!(concat!(env!(\"OUT_DIR\"), \"/gen.rs\"));",
            "macro_rules! m { ($f:expr) => { include!($f); } }",
            "#[path = \"a\\\\b.rs\"] mod b;",
            "#[cfg_attr(unix, path)] mod c;",
            "include!(b\"bytes.rs\");",
        ] {
            assert_eq!(included_paths(text), None, "{text}");
        }
    }

    #[test]
    fn exported_macros_are_read_from_code_only() {
        assert!(defines_exported_macro(
            "#[macro_export]\nmacro_rules! m { () => {} }"
        ));
        assert!(defines_exported_macro(
            "#[proc_macro_derive(Thing)]\npub fn thing() {}"
        ));
        assert!(!defines_exported_macro(
            "// #[macro_export]\nconst S: &str = \"#[macro_export]\";"
        ));
        assert!(defines_exported_macro(
            "#[cfg_attr(feature = \"x\", macro_export)]\nmacro_rules! m { () => {} }"
        ));
        assert!(!defines_exported_macro(
            "struct Root { proc_macro: bool }\nfn f(r: Root) -> bool { r.proc_macro }"
        ));
    }

    /// A `#[path]` inside nested inline modules resolves from a deeper
    /// directory; every depth counts.
    #[test]
    fn a_path_inside_nested_inline_modules_reaches_out_from_every_depth() -> Result<(), String> {
        let tree = Tree::new("nested")?;
        tree.write(
            "crates/a/src/lib.rs",
            "mod outer { mod inner { #[path = \"../../../../shared/x.rs\"] mod x; } }\n",
        )?;
        tree.write("crates/b/src/lib.rs", "pub fn b() {}\n")?;
        tree.write(
            "tool/src/lib.rs",
            "include!(concat!(\"opaque\", \".rs\"));\n",
        )?;
        // `lib.rs` is a crate root, so its inline modules resolve from
        // `crates/a/src/outer/inner`, and the path climbs to
        // `crates/shared/x.rs`. Without nesting the scan would resolve it
        // to `shared/x.rs` at the repository root.
        let observed = unreached(&tree, &["crates/shared/x.rs"]);
        if observed != ["b"] {
            return Err(format!("unreached {observed:?}, expected [\"b\"]"));
        }
        Ok(())
    }

    /// A pulled-in file that declares `mod kid;` compiles the file beside it,
    /// so a change there reaches the package that pulls the parent in.
    #[test]
    fn a_pulled_in_file_with_child_modules_reaches_its_directory() -> Result<(), String> {
        let tree = Tree::new("child")?;
        tree.write("crates/a/src/lib.rs", "pub mod parent;\n")?;
        tree.write("crates/a/src/parent.rs", "mod kid;\n")?;
        tree.write("crates/a/src/kid.rs", "pub fn kid() {}\n")?;
        tree.write(
            "crates/b/src/lib.rs",
            "#[path = \"../../a/src/parent.rs\"]\nmod parent;\n",
        )?;
        tree.write("tool/src/lib.rs", "pub fn tool() {}\n")?;
        let observed = unreached(&tree, &["crates/a/src/kid.rs"]);
        if observed != ["tool"] {
            return Err(format!("unreached {observed:?}, expected [\"tool\"]"));
        }
        Ok(())
    }

    /// The files beside a pulled-in parent are scanned too, so what they pull
    /// in from elsewhere reaches the package.
    #[test]
    fn a_child_module_of_a_pulled_in_file_is_scanned_for_its_own_reach() -> Result<(), String> {
        let tree = Tree::new("grandchild")?;
        tree.write("crates/a/src/lib.rs", "pub fn a() {}\n")?;
        tree.write("shared/parent.rs", "pub mod kid;\n")?;
        tree.write("shared/kid.rs", "include!(\"../elsewhere/data.rs\");\n")?;
        tree.write(
            "crates/b/src/lib.rs",
            "#[path = \"../../../shared/parent.rs\"]\nmod parent;\n",
        )?;
        tree.write("tool/src/lib.rs", "pub fn tool() {}\n")?;
        let observed = unreached(&tree, &["elsewhere/data.rs"]);
        if observed != ["a", "tool"] {
            return Err(format!(
                "unreached {observed:?}, expected [\"a\", \"tool\"]"
            ));
        }
        Ok(())
    }

    #[test]
    fn child_module_and_manifest_target_forms_are_read_conservatively() {
        for text in [
            "mod x;",
            "pub(crate) mod x;",
            "macro_rules! m { ($n:ident) => { mod $n; } }",
        ] {
            assert!(declares_child_module(text), "{text}");
        }
        assert!(!declares_child_module("mod tests { fn t() {} }\n// mod x;"));
        for manifest in [
            "[lib]\npath = \"../shared/lib.rs\"\n",
            "[package]\nname = \"p\"\nbuild = \"../build.rs\"\n",
            "[[test]]\nname = \"t\"\npath = '../tests/t.rs'\n",
        ] {
            assert!(manifest_targets_leave_package(manifest), "{manifest}");
        }
        for manifest in [
            "[lib] # shared\npath = \"../shared/lib.rs\"\n",
            "[ lib ]\npath = \"src/../../x.rs\"\n",
            "lib = { path = \"./../x.rs\" }\n",
            "bin = [{ name = \"b\", path = \"/abs/b.rs\" }]\n",
            "bin = [{ name = \"o'brien\", path = \"../b.rs\" }]\n",
            "lib = { name = 'it\"s', path = \"./../x.rs\" }\n",
            "[lib]\npath = \"\\x2e\\x2e/x.rs\"\n",
            "[lib]\n\"path\" = \"/abs/b.rs\"\n",
            "[lib]\npath = \"D:lib.rs\"\n",
            "[target.'cfg(unix)'.dependencies]\nx = { path = \"../x\" }\n[[bin]]\npath = \"../b.rs\"\n",
        ] {
            assert!(manifest_targets_leave_package(manifest), "{manifest}");
        }
        assert!(!manifest_targets_leave_package(
            "[package]\ninclude = [\n  \"/README.md\",\n]\n[package.metadata.binstall]\npkg-url = \"https://example.com/{ version }\"\n"
        ));
        assert!(!manifest_targets_leave_package(
            "[lib]\npath = \"src/lib.rs\"\n[dependencies]\nother = { path = \"../other\" }\n[dependencies.x]\npath = \"../x\"\n[target.'cfg(unix)'.dev-dependencies]\ny = { path = \"../y\" }\n[patch.crates-io]\nz = { path = \"../z\" }\n"
        ));
    }

    /// A reached package that compiles an exported macro anywhere can change
    /// a dependent's tests even when the changed file holds no macro (a new
    /// `mod macros;` wiring an existing one in): nothing is left unreached.
    #[test]
    fn a_reached_package_compiling_an_exported_macro_leaves_nothing_unreached() -> Result<(), String>
    {
        let tree = tree("macro")?;
        tree.write(
            "crates/a/src/macros.rs",
            "#[macro_export]\nmacro_rules! cases { () => {} }\n",
        )?;
        let observed = unreached(&tree, &["crates/a/src/other.rs"]);
        if !observed.is_empty() {
            return Err(format!("unreached {observed:?}, expected none"));
        }
        // The same tree without the macro skips `tool` as before, even with
        // a macro in test fixture data, which no dependent can import.
        tree.write("crates/a/src/macros.rs", "pub fn plain() {}\n")?;
        tree.write(
            "crates/a/tests/fixtures/data.rs",
            "#[macro_export]\nmacro_rules! fixture { () => {} }\n",
        )?;
        let observed = unreached(&tree, &["crates/a/src/other.rs"]);
        if observed != ["b", "tool"] {
            return Err(format!(
                "unreached {observed:?}, expected [\"b\", \"tool\"]"
            ));
        }
        Ok(())
    }

    /// A nested `target` directory is a module like any other; a symbolic
    /// link makes its package unreadable, so reached.
    #[test]
    fn nested_target_directories_are_scanned_and_symbolic_links_fail_closed() -> Result<(), String>
    {
        let tree = tree("links")?;
        tree.write(
            "tool/src/target/mod.rs",
            "#[path = \"../../../support/extra.rs\"]\nmod extra;\n",
        )?;
        let observed = unreached(&tree, &["support/extra.rs"]);
        if observed != Vec::<String>::new() {
            return Err(format!(
                "nested target: unreached {observed:?}, expected none"
            ));
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(
                tree.root().join("support"),
                tree.root().join("crates/b/src/linked"),
            )
            .map_err(|error| error.to_string())?;
            let observed = unreached(&tree, &["docs/guide.md"]);
            if observed.contains(&"b".to_string()) {
                return Err(format!(
                    "symlink: unreached {observed:?}, `b` must be reached"
                ));
            }
        }
        Ok(())
    }

    /// Included data is reach but not code: a document that mentions
    /// `include!(..)` does not make its includer opaque.
    #[test]
    fn included_data_is_a_place_not_code() -> Result<(), String> {
        let tree = tree("data")?;
        tree.write(
            "crates/b/src/main.rs",
            "const NOTES: &str = include_str!(\"../../../docs/notes.md\");\nfn main() {}\n",
        )?;
        tree.write("docs/notes.md", "Use `include!(concat!(..))` with care.\n")?;
        let observed = unreached(&tree, &["docs/notes.md"]);
        if observed != ["a", "tool"] {
            return Err(format!("data change: unreached {observed:?}"));
        }
        let observed = unreached(&tree, &["docs/other.md"]);
        if observed != ["a", "b", "tool"] {
            return Err(format!("other change: unreached {observed:?}"));
        }
        Ok(())
    }
}
