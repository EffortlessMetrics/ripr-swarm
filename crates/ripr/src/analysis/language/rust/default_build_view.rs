//! The default-build view of integration-test sources (#19134 row 6).
//!
//! A crate can keep a second, same-named type in a test module that only a
//! custom `cfg` compiles (`#![cfg(test_node_semver)]` in `tests/node/mod.rs`),
//! with the test file's imports switched on the same `cfg`. Read as text, the
//! workspace then holds two types and two methods of one name, and every
//! identity check refuses. A plain `cargo test` compiles neither the module
//! nor the gated import, so the tests it runs call the library's type.
//!
//! This step rewrites the loaded bytes of files under `tests/` to what that
//! plain build compiles, for names the package itself declares as custom
//! `cfg`s and that nothing in the checkout can set ([`names_off_by_default`]).
//! Only whitespace replaces text, so every remaining line and column keeps its
//! position. The reading is of the default build: a build that passes
//! `--cfg NAME` through `RUSTFLAGS` compiles other code, and this analysis
//! does not describe it. Library, binary, bench and example sources are never
//! rewritten.

use crate::analysis::facts::cfg_predicates::cfg_attribute_decided_with_atoms_off;
use ra_ap_syntax::{AstNode, ast};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Predicate atoms rustc or Cargo sets on its own. A package cannot make one
/// of these a custom name by declaring it.
const COMPILER_SET_ATOMS: &[&str] = &[
    "test",
    "doc",
    "doctest",
    "debug_assertions",
    "proc_macro",
    "miri",
    "unix",
    "windows",
    "clippy",
    "rustfmt",
    "overflow_checks",
    "ub_checks",
    "panic",
    "fmt_debug",
    "sanitize",
    "relocation_model",
    "target_thread_local",
    "feature",
    "all",
    "any",
    "not",
    "cfg",
    "cfg_attr",
    "true",
    "false",
    "docsrs",
    "kani",
    "loom",
    "fuzzing",
    "coverage",
    "coverage_nightly",
    "tarpaulin",
    "tarpaulin_include",
];

pub(super) fn apply(
    root: &Path,
    mut loaded_files: Vec<(PathBuf, Vec<u8>)>,
) -> Vec<(PathBuf, Vec<u8>)> {
    let gated_tests = |path: &Path, bytes: &[u8]| {
        under_tests_directory(path) && super::contains_bytes(bytes, b"cfg")
    };
    if !loaded_files
        .iter()
        .any(|(path, bytes)| gated_tests(path, bytes))
    {
        return loaded_files;
    }
    let mut manifests = BTreeMap::new();
    let mut by_package: BTreeMap<PathBuf, Vec<usize>> = BTreeMap::new();
    for (position, (path, _)) in loaded_files.iter().enumerate() {
        if let Some(package) = super::owning_manifest_dir(root, path, &mut manifests) {
            by_package.entry(package).or_default().push(position);
        }
    }
    let mut views: Vec<(usize, String)> = Vec::new();
    for (package, members) in &by_package {
        if !members.iter().any(|position| {
            let (path, bytes) = &loaded_files[*position];
            gated_tests(path, bytes)
        }) {
            continue;
        }
        let build_script = package.join("build.rs");
        let loaded_script = members
            .iter()
            .map(|position| &loaded_files[*position])
            .find(|(path, _)| *path == build_script)
            .map(|(_, bytes)| bytes);
        let mut names = names_off_by_default(root, package, loaded_script);
        if names.is_empty() {
            continue;
        }
        // Code text (comments and literals masked) of each member, or `None`
        // for bytes that are not UTF-8.
        let mut tests: Vec<(usize, Option<String>)> = Vec::new();
        for position in members {
            let (path, bytes) = &loaded_files[*position];
            if *path == build_script {
                continue;
            }
            let text = std::str::from_utf8(bytes).ok();
            if under_tests_directory(path) {
                tests.push((*position, text.map(str::to_string)));
            } else {
                // The view covers test sources only. A name the library, a
                // binary, a bench or an example also reads stays undecided,
                // so one crate is never read two ways.
                match text {
                    Some(text) => names.retain(|name| !spells_word(text, name)),
                    None => names.clear(),
                }
            }
        }
        // A name is used only if every test source that spells it is fully
        // rewritten for it. Dropping one name can leave another spelled, so
        // repeat until the set is stable.
        let package_views = loop {
            if names.is_empty() {
                break Vec::new();
            }
            let mut dropped: BTreeSet<String> = BTreeSet::new();
            let mut package_views = Vec::new();
            for (position, text) in &tests {
                let Some(text) = text else {
                    dropped.extend(names.iter().cloned());
                    continue;
                };
                if !names.iter().any(|name| spells_word(text, name)) {
                    continue;
                }
                match default_build_text(text, &names) {
                    Some(view) => {
                        dropped.extend(
                            names
                                .iter()
                                .filter(|name| spells_word(&view, name))
                                .cloned(),
                        );
                        package_views.push((*position, view));
                    }
                    None => {
                        dropped.extend(names.iter().filter(|name| spells_word(text, name)).cloned())
                    }
                }
            }
            if dropped.is_empty() {
                break package_views;
            }
            names.retain(|name| !dropped.contains(name));
        };
        views.extend(package_views);
    }
    for (position, view) in views {
        loaded_files[position].1 = view.into_bytes();
    }
    loaded_files
}

/// Whether `text` spells `name` as a whole word outside comments and string
/// literals.
fn spells_word(text: &str, name: &str) -> bool {
    if !text.contains(name) {
        return false;
    }
    crate::analysis::extract::mask_comments_and_strings(text)
        .split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
        .any(|word| word == name)
}

/// A file below a `tests` directory and not below a `src` directory.
fn under_tests_directory(path: &Path) -> bool {
    let mut tests = false;
    for component in path.components() {
        match component.as_os_str().to_str() {
            Some("src") => return false,
            Some("tests") => tests = true,
            _ => {}
        }
    }
    tests
}

/// The custom `cfg` names of the package at `package` that a plain
/// `cargo test` leaves off. A name qualifies only with all of:
///
/// - the package's own `build.rs` declares it with the literal
///   `rustc-check-cfg=cfg(NAME)`, and the name is not one rustc or common
///   tooling sets;
/// - the build script cannot set it: it is readable as a list of whole
///   literal directives ([`declared_and_never_set`]) and none of them is
///   `rustc-cfg=NAME`;
/// - the manifest parses, names no `build` script path, has no build
///   dependencies (a helper crate could print a name this text never
///   spells) and does not mention `rustflags`;
/// - no `.cargo/config.toml` or `.cargo/config` sits at the package
///   directory or above it inside the analysis root, and a `rust-toolchain`
///   file there only pins a channel ([`toolchain_file_only_pins_a_channel`]).
///   Above the analysis root, up to the top of the git work tree that holds
///   it, the same files are read too ([`above_root_allows`]). Files past the
///   work-tree top are the caller's environment, like an exported
///   `RUSTFLAGS`.
///
/// Anything else answers the empty set, which leaves every file as written.
fn names_off_by_default(
    root: &Path,
    package: &Path,
    loaded_build_script: Option<&Vec<u8>>,
) -> BTreeSet<String> {
    let none = BTreeSet::new();
    // Cargo authority is read both as the analysed snapshot holds it and as
    // the working tree holds it: a local edit to a manifest, config or
    // toolchain file must not decide what the committed build compiles, and
    // an untracked one still steers a local `cargo test`.
    let Some(manifests) = authority_views(root, &package.join("Cargo.toml")) else {
        return none;
    };
    if manifests.is_empty() || !manifests.iter().all(|text| package_manifest_allows(text)) {
        return none;
    }
    for (depth, ancestor) in package.ancestors().enumerate() {
        // A workspace root above the package owns the profiles Cargo uses.
        if depth > 0 {
            let Some(above) = authority_views(root, &ancestor.join("Cargo.toml")) else {
                return none;
            };
            if !above.iter().all(|text| manifest_has_no_rustflags(text)) {
                return none;
            }
        }
        for config in [".cargo/config.toml", ".cargo/config"] {
            if authority_views(root, &ancestor.join(config)).is_none_or(|views| !views.is_empty()) {
                return none;
            }
        }
        // A toolchain file can run whatever compiler the checkout points at,
        // which can add `--cfg` on its own. Only a channel pin is accepted;
        // the file is parsed, since a key can be spelled with escapes.
        for (toolchain, legacy) in [("rust-toolchain.toml", false), ("rust-toolchain", true)] {
            let Some(views) = authority_views(root, &ancestor.join(toolchain)) else {
                return none;
            };
            if !views
                .iter()
                .all(|text| toolchain_file_only_pins_a_channel(text, legacy))
            {
                return none;
            }
        }
    }
    if !above_root_allows(root) {
        return none;
    }
    let read;
    let script = match loaded_build_script {
        Some(bytes) => bytes,
        None => match crate::analysis::committed_source::read_source_bytes(
            root,
            &package.join("build.rs"),
        ) {
            Ok(Some(bytes)) => {
                read = bytes;
                &read
            }
            _ => return none,
        },
    };
    let Ok(script) = std::str::from_utf8(script) else {
        return none;
    };
    declared_and_never_set(script)
}

/// Top-level tables of a cargo configuration file that cannot change what
/// rustc compiles in a plain `cargo test` on their own: aliases apply only to
/// the command they name, and the rest configure the network, registries,
/// sources, the terminal and `cargo new`. `build`, `target` and `env` are
/// read key by key ([`config_above_root_is_inert`]).
const INERT_CONFIG_TABLES: &[&str] = &[
    "alias",
    "net",
    "http",
    "registry",
    "registries",
    "source",
    "term",
    "cargo-new",
    "credential-alias",
];

/// `[build]` keys that pick neither the compiler nor its flags.
const INERT_BUILD_KEYS: &[&str] = &["jobs", "target-dir", "incremental", "dep-info-basedir"];

/// `[target.<triple or cfg>]` keys that do not change what rustc compiles:
/// the linker and archiver run after it, the runner runs the built test.
/// Any other key (`rustflags`, or a `<links>` table that overrides a build
/// script's output with `rustc-cfg`) refuses.
const INERT_TARGET_KEYS: &[&str] = &["linker", "runner", "ar"];

/// Whether the Cargo authority files above the analysis root leave the
/// default build alone (#19993). Cargo reads `.cargo/config.toml` in every
/// directory above the one it runs in, and a workspace manifest wherever it
/// is, so a narrowed `--root` below them would otherwise read a build the
/// real one does not compile. The walk covers each directory strictly above
/// `root` up to and including the top of the git work tree that holds it
/// (the nearest ancestor with a `.git` entry), never past it, so the answer
/// stays a function of the checkout; with no work tree above the root,
/// nothing is walked. Files there are read from the working tree:
///
/// - a `.cargo/config.toml` or `.cargo/config` passes
///   [`config_above_root_is_inert`];
/// - a `Cargo.toml` spells no `rustflags` key;
/// - a toolchain file only pins a channel.
///
/// Anything unreadable refuses, as below the root.
fn above_root_allows(root: &Path) -> bool {
    let Ok(root) = std::fs::canonicalize(root) else {
        return false;
    };
    let Some(top) = root
        .ancestors()
        .find(|dir| dir.join(".git").symlink_metadata().is_ok())
    else {
        return true;
    };
    for dir in root.ancestors().skip(1) {
        if !dir.starts_with(top) {
            break;
        }
        for config in [".cargo/config.toml", ".cargo/config"] {
            match working_tree_text(&dir.join(config)) {
                None => return false,
                Some(Some(text)) if !config_above_root_is_inert(&text) => return false,
                Some(_) => {}
            }
        }
        match working_tree_text(&dir.join("Cargo.toml")) {
            None => return false,
            Some(Some(text)) if !manifest_has_no_rustflags(&text) => return false,
            Some(_) => {}
        }
        for (toolchain, legacy) in [("rust-toolchain.toml", false), ("rust-toolchain", true)] {
            match working_tree_text(&dir.join(toolchain)) {
                None => return false,
                Some(Some(text)) if !toolchain_file_only_pins_a_channel(&text, legacy) => {
                    return false;
                }
                Some(_) => {}
            }
        }
        if dir == top {
            break;
        }
    }
    true
}

/// The working-tree text of the file at `path`: `Some(None)` when it is
/// absent, `None` when it cannot be read as a regular UTF-8 file.
fn working_tree_text(path: &Path) -> Option<Option<String>> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => crate::bounded_input::read_metadata_toml(path)
            .ok()
            .map(Some),
        Ok(_) => None,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(None),
        Err(_) => None,
    }
}

/// The condition [`above_root_allows`] puts on a cargo configuration file:
/// it parses, spells no `rustflags` key, and every top-level table is one of
/// [`INERT_CONFIG_TABLES`] or a `build`, `target` or `env` table that holds
/// only keys that leave the compiler and its flags alone. An `[env]` entry
/// may not name a `RUST*` or `CARGO*` variable.
fn config_above_root_is_inert(text: &str) -> bool {
    let Ok(table) = text.parse::<toml::Table>() else {
        return false;
    };
    let only_keys = |value: &toml::Value, allowed: &[&str]| {
        value
            .as_table()
            .is_some_and(|table| table.keys().all(|key| allowed.contains(&key.as_str())))
    };
    !table_has_key(&table, "rustflags")
        && table.iter().all(|(key, value)| match key.as_str() {
            "build" => only_keys(value, INERT_BUILD_KEYS),
            "target" => value.as_table().is_some_and(|targets| {
                targets
                    .values()
                    .all(|target| only_keys(target, INERT_TARGET_KEYS))
            }),
            "env" => value.as_table().is_some_and(|variables| {
                variables.keys().all(|name| {
                    let upper = name.to_ascii_uppercase();
                    !upper.starts_with("RUST") && !upper.starts_with("CARGO")
                })
            }),
            other => INERT_CONFIG_TABLES.contains(&other),
        })
}

/// The texts of one Cargo authority file: its content at the analysed
/// snapshot and its content in the working tree, each when present. `None`
/// when either cannot be read as a regular UTF-8 file (a link, a directory,
/// an unreadable or oversized file), which decides nothing. An absent file
/// answers no text.
fn authority_views(root: &Path, relative: &Path) -> Option<Vec<String>> {
    let absent = |error: &std::io::Error| error.kind() == std::io::ErrorKind::NotFound;
    let mut views = Vec::new();
    match crate::analysis::committed_source::read_cargo_manifest(root, relative) {
        Ok(Some(bytes)) => views.push(String::from_utf8(bytes).ok()?),
        Ok(None) => {}
        Err(error) if absent(&error) => {}
        Err(_) => return None,
    }
    let path = root.join(relative);
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => {
            let text = crate::bounded_input::read_metadata_toml_with_limit(
                &path,
                crate::bounded_input::MAX_METADATA_TOML_BYTES,
            )
            .ok()?;
            if !views.contains(&text) {
                views.push(text);
            }
        }
        Ok(_) => return None,
        Err(error) if absent(&error) => {}
        Err(_) => return None,
    }
    Some(views)
}

/// A manifest that parses and spells no `rustflags` key.
fn manifest_has_no_rustflags(manifest: &str) -> bool {
    manifest
        .parse::<toml::Table>()
        .is_ok_and(|table| !manifest.contains("rustflags") && !table_has_key(&table, "rustflags"))
}

/// The package manifest conditions of [`names_off_by_default`].
fn package_manifest_allows(manifest: &str) -> bool {
    let Ok(table) = manifest.parse::<toml::Table>() else {
        return false;
    };
    let names_build_script = table
        .get("package")
        .and_then(toml::Value::as_table)
        .is_some_and(|package| package.contains_key("build"));
    let has_build_dependencies = |table: &toml::Table| {
        ["build-dependencies", "build_dependencies"]
            .iter()
            .any(|key| table.contains_key(*key))
    };
    let target_build_dependencies = table
        .get("target")
        .and_then(toml::Value::as_table)
        .is_some_and(|targets| {
            targets
                .values()
                .any(|target| target.as_table().is_none_or(has_build_dependencies))
        });
    !names_build_script
        && !has_build_dependencies(&table)
        && !target_build_dependencies
        && manifest_has_no_rustflags(manifest)
}

/// Whether a parsed TOML table spells `key` at any depth. The text check
/// beside it misses a key written with escapes (`"rust\u0066lags"`).
fn table_has_key(table: &toml::Table, key: &str) -> bool {
    table
        .iter()
        .any(|(name, value)| name == key || value_has_key(value, key))
}

fn value_has_key(value: &toml::Value, key: &str) -> bool {
    match value {
        toml::Value::Table(table) => table_has_key(table, key),
        toml::Value::Array(values) => values.iter().any(|value| value_has_key(value, key)),
        _ => false,
    }
}

/// Whether a `rust-toolchain(.toml)` file does nothing but pin a channel.
/// Accepted: one `[toolchain]` table whose keys are `channel` (a plain
/// release name), `components`, `targets` and `profile`; and, for the legacy
/// file name only, a single bare release name. A `path` key in any spelling,
/// a bare filesystem path, any other key and anything that does not parse
/// refuse.
fn toolchain_file_only_pins_a_channel(text: &str, legacy: bool) -> bool {
    let plain_release_name = |name: &str| {
        !name.is_empty()
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
    };
    if legacy && plain_release_name(text.trim()) {
        return true;
    }
    let Ok(table) = text.parse::<toml::Table>() else {
        return false;
    };
    table.len() == 1
        && table
            .get("toolchain")
            .and_then(toml::Value::as_table)
            .is_some_and(|toolchain| {
                toolchain.iter().all(|(key, value)| match key.as_str() {
                    "channel" => value.as_str().is_some_and(plain_release_name),
                    "components" | "targets" | "profile" => true,
                    _ => false,
                })
            })
}

fn is_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Every identifier a readable build script may spell, besides the names it
/// declares itself. The list is an allow-list on purpose: a build script is a
/// program, and the only effects these names reach are printing a literal
/// directive, reading an environment variable, and running one captured
/// child ([`spawned_programs_only_probe_the_compiler`]). File, network, raw
/// descriptor and conversion APIs are absent, as are `as`, `unsafe`, `extern`,
/// `mod`, `impl`, `struct` and every macro but `println!`.
const SCRIPT_VOCABULARY: &[&str] = &[
    "fn",
    "let",
    "if",
    "else",
    "return",
    "use",
    "match",
    "for",
    "in",
    "while",
    "loop",
    "break",
    "continue",
    "mut",
    "const",
    "static",
    "pub",
    "true",
    "false",
    "Option",
    "Some",
    "None",
    "Result",
    "Ok",
    "Err",
    "bool",
    "u8",
    "u16",
    "u32",
    "u64",
    "u128",
    "usize",
    "i8",
    "i16",
    "i32",
    "i64",
    "i128",
    "isize",
    "str",
    "String",
    "std",
    "env",
    "process",
    "Command",
    "var",
    "var_os",
    "new",
    "arg",
    "output",
    "ok",
    "stdout",
    "from_utf8",
    "split",
    "next",
    "parse",
    "unwrap",
    "unwrap_or",
    "unwrap_or_default",
    "expect",
    "is_some",
    "is_none",
    "is_ok",
    "is_err",
    "starts_with",
    "ends_with",
    "contains",
    "trim",
    "map",
    "and_then",
    "filter",
    "to_string",
    "len",
    "is_empty",
    "nth",
    "strip_prefix",
    "strip_suffix",
    "split_whitespace",
    "lines",
    "println",
    "main",
];

/// Names with a fixed role in the checks below; a script that declares one of
/// its own is not read.
const SCRIPT_RESERVED: &[&str] = &[
    "std", "env", "process", "Command", "var", "var_os", "new", "arg", "println",
];

/// The arguments a compiler version probe passes.
const PROBE_ARGUMENTS: &[&str] = &["\"--version\"", "\"-V\"", "\"-vV\"", "\"--verbose\""];

/// `LITERAL` when `arguments` is exactly `("LITERAL")` with no escape, no
/// quote, no line break and no format placeholder inside.
fn sole_plain_literal(arguments: &str) -> Option<&str> {
    let inner = arguments
        .trim()
        .strip_prefix('(')?
        .strip_suffix(')')?
        .trim()
        .strip_prefix('"')?
        .strip_suffix('"')?;
    (!inner.contains(['"', '\\', '{', '}', '\n', '\r'])).then_some(inner)
}

fn without_whitespace(node: &ra_ap_syntax::SyntaxNode) -> String {
    node.text()
        .to_string()
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect()
}

/// Whether the only child process the script can run is `$RUSTC` with a
/// version flag, its output captured. Every `Command` outside a `use` is the
/// callee `Command::new(NAME)`; `NAME` is bound once in the whole script, by
/// `let NAME = env::var_os("RUSTC")..`; `new` appears nowhere else; and every
/// `arg` is the method call `.arg("--version")` (or another flag of
/// [`PROBE_ARGUMENTS`]). The vocabulary has no `args`, `status`, `spawn`,
/// `current_dir` or `stdin`, and `env` is admitted only as a path segment, so
/// the child runs with the script's own environment and its output can only
/// be captured.
fn spawned_programs_only_probe_the_compiler(file: &ast::SourceFile) -> bool {
    use ra_ap_syntax::ast::{HasArgList, HasName};
    let sole_argument = |list: Option<ast::ArgList>| {
        let mut arguments = list?.args();
        let first = arguments.next()?;
        arguments.next().is_none().then_some(first)
    };
    let bound_to_rustc = |name: &str| {
        let mut binders = file
            .syntax()
            .descendants()
            .filter_map(ast::IdentPat::cast)
            .filter(|pat| pat.name().is_some_and(|bound| bound.text() == name));
        let (Some(binder), None) = (binders.next(), binders.next()) else {
            return false;
        };
        // No `const`, `static`, function or parameter of the name either:
        // the one `let` is the only thing the name can mean.
        let declarations = file
            .syntax()
            .descendants()
            .filter_map(ast::Name::cast)
            .filter(|declared| declared.text() == name)
            .count();
        if declarations != 1 {
            return false;
        }
        if binder.mut_token().is_some() || binder.ref_token().is_some() {
            return false;
        }
        let Some(statement) = binder.syntax().parent().and_then(ast::LetStmt::cast) else {
            return false;
        };
        let Some(initializer) = statement.initializer() else {
            return false;
        };
        let text = without_whitespace(initializer.syntax());
        let call = text
            .strip_prefix("std::")
            .unwrap_or(&text)
            .strip_prefix("env::var");
        let call = call.map(|rest| rest.strip_prefix("_os").unwrap_or(rest));
        call.and_then(|rest| rest.strip_prefix("(\"RUSTC\")"))
            .is_some_and(|tail| matches!(tail, "?" | ".unwrap()" | ""))
            && statement.let_else().is_none()
    };
    for name in file.syntax().descendants().filter_map(ast::NameRef::cast) {
        let inside_use = name
            .syntax()
            .ancestors()
            .any(|node| ast::Use::can_cast(node.kind()));
        let spelled = name.text().to_string();
        // A module or constructor name used as a method is another API:
        // `.env(..)` on the probe sets the child's environment.
        if SCRIPT_RESERVED.contains(&spelled.as_str())
            && spelled != "arg"
            && name
                .syntax()
                .parent()
                .is_some_and(|parent| !ast::PathSegment::can_cast(parent.kind()))
        {
            return false;
        }
        match spelled.as_str() {
            "Command" | "new" if !inside_use => {
                // `Command::new` as the callee of a one-argument call.
                let Some(path) = name
                    .syntax()
                    .ancestors()
                    .filter_map(ast::PathExpr::cast)
                    .next()
                else {
                    return false;
                };
                let spelled = without_whitespace(path.syntax());
                if !matches!(
                    spelled.as_str(),
                    "Command::new" | "process::Command::new" | "std::process::Command::new"
                ) {
                    return false;
                }
                let Some(call) = path.syntax().parent().and_then(ast::CallExpr::cast) else {
                    return false;
                };
                let Some(ast::Expr::PathExpr(program)) = sole_argument(call.arg_list()) else {
                    return false;
                };
                let program = without_whitespace(program.syntax());
                if !program.bytes().all(is_name_byte) || !bound_to_rustc(&program) {
                    return false;
                }
            }
            "arg" => {
                let Some(call) = name.syntax().parent().and_then(ast::MethodCallExpr::cast) else {
                    return false;
                };
                let Some(argument) = sole_argument(call.arg_list()) else {
                    return false;
                };
                if !PROBE_ARGUMENTS.contains(&without_whitespace(argument.syntax()).as_str()) {
                    return false;
                }
            }
            _ => {}
        }
    }
    true
}

/// The names a build script declares with `rustc-check-cfg=cfg(NAME)` and
/// cannot itself set, per [`names_off_by_default`]. The script must be
/// readable in full: it parses; it spells only [`SCRIPT_VOCABULARY`] and
/// names it declares; its only macro is `println!` with one plain string
/// literal; and its only child process is the compiler version probe. Then
/// what it prints is the list of those literals. Anything else answers the
/// empty set.
fn declared_and_never_set(script: &str) -> BTreeSet<String> {
    use ra_ap_syntax::ast::HasName;
    let none = BTreeSet::new();
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(script) else {
        return none;
    };
    let file = parse.tree();
    let mut local: BTreeSet<String> = BTreeSet::new();
    for node in file.syntax().descendants() {
        let name = if let Some(function) = ast::Fn::cast(node.clone()) {
            function.name()
        } else if let Some(pattern) = ast::IdentPat::cast(node.clone()) {
            pattern.name()
        } else if let Some(parameter) = ast::Const::cast(node.clone()) {
            parameter.name()
        } else if let Some(item) = ast::Static::cast(node) {
            item.name()
        } else {
            None
        };
        if let Some(name) = name {
            local.insert(name.text().to_string());
        }
    }
    if local
        .iter()
        .any(|name| SCRIPT_RESERVED.contains(&name.as_str()))
    {
        return none;
    }
    let code = crate::analysis::extract::mask_comments_and_strings(script);
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    let mut printlns_spelled = 0usize;
    let mut cursor = 0;
    while let Some(found) = code[cursor..].find(is_word) {
        let start = cursor + found;
        let end = code[start..]
            .find(|ch: char| !is_word(ch))
            .map_or(code.len(), |len| start + len);
        let word = &code[start..end];
        cursor = end;
        // `out.stdout` reads a captured child's bytes; any other `stdout`
        // is the handle itself or a child told where to write.
        let allowed = match word {
            "stdout" => {
                code[..start].trim_end().ends_with('.')
                    && !code[end..].trim_start().starts_with('(')
            }
            _ if word.starts_with(|ch: char| ch.is_ascii_digit()) => word
                .bytes()
                .all(|byte| byte.is_ascii_digit() || byte == b'_'),
            _ => SCRIPT_VOCABULARY.contains(&word) || local.contains(word),
        };
        if !allowed {
            return none;
        }
        printlns_spelled += usize::from(word == "println");
    }
    // Attributes and macro fragments bring syntax the word check does not
    // weigh.
    if code.contains(['#', '$']) || !spawned_programs_only_probe_the_compiler(&file) {
        return none;
    }
    let mut declared = BTreeSet::new();
    let mut set = BTreeSet::new();
    let mut printlns_read = 0usize;
    for call in file.syntax().descendants().filter_map(ast::MacroCall::cast) {
        let name = call.path().map(|path| without_whitespace(path.syntax()));
        if name.as_deref() != Some("println") {
            return none;
        }
        printlns_read += 1;
        let Some(literal) = call
            .token_tree()
            .map(|tree| tree.syntax().text().to_string())
            .as_deref()
            .and_then(sole_plain_literal)
            .map(str::to_string)
        else {
            return none;
        };
        let Some(directive) = literal
            .strip_prefix("cargo::")
            .or_else(|| literal.strip_prefix("cargo:"))
        else {
            // Not a directive; but text that names one is not read further.
            if literal.contains("rustc-cfg") || literal.contains("rustc-check-cfg") {
                return none;
            }
            continue;
        };
        let is_name = |text: &str| !text.is_empty() && text.bytes().all(is_name_byte);
        if let Some(value) = directive.strip_prefix("rustc-check-cfg=") {
            match value
                .strip_prefix("cfg(")
                .and_then(|rest| rest.strip_suffix(')'))
            {
                Some(name) if is_name(name) => declared.insert(name.to_string()),
                _ => return none,
            };
        } else if let Some(value) = directive.strip_prefix("rustc-cfg=") {
            if !is_name(value) {
                return none;
            }
            set.insert(value.to_string());
        } else if directive.contains("rustc-cfg") || directive.contains("rustc-check-cfg") {
            return none;
        }
    }
    // A `println` inside another macro's tokens is not a call this read saw.
    if printlns_read != printlns_spelled {
        return none;
    }
    declared.retain(|name| {
        !set.contains(name)
            && !COMPILER_SET_ATOMS.contains(&name.as_str())
            // The compiler owns the whole `target_` family, bare forms
            // included (`target_has_atomic`, `target_thread_local`).
            && !name.starts_with("target_")
    });
    declared
}

/// `text` as the default build compiles it, or `None` when it cannot be
/// rewritten safely or nothing in it is decided. A file whose own inner
/// `#![cfg(..)]` is decided off becomes blank. Otherwise an item under an
/// outer `#[cfg(..)]` decided off becomes blank, and a `#[cfg(..)]` decided on
/// is removed and leaves its node in place. A decided-off gate on anything
/// that is not an item (a field, a variant, a statement, a match arm), or a
/// decided inner attribute below the file level, answers `None`: removing such
/// a node can leave text that no longer parses.
fn default_build_text(text: &str, off: &BTreeSet<String>) -> Option<String> {
    let parse = crate::analysis::syntax::parse_clean_source_file(text)?;
    let file = parse.tree();
    let range = |node: &ra_ap_syntax::SyntaxNode| {
        let range = node.text_range();
        (usize::from(range.start()), usize::from(range.end()))
    };
    let mut blank: Vec<(usize, usize)> = Vec::new();
    for attr in file.syntax().descendants().filter_map(ast::Attr::cast) {
        let Some(compiled) =
            cfg_attribute_decided_with_atoms_off(&attr.syntax().text().to_string(), off)
        else {
            continue;
        };
        let parent = attr.syntax().parent()?;
        if attr.excl_token().is_some() {
            if parent != *file.syntax() {
                return None;
            }
            if !compiled {
                blank.clear();
                blank.push((0, text.len()));
                break;
            }
            blank.push(range(attr.syntax()));
        } else if compiled {
            blank.push(range(attr.syntax()));
        } else if ast::Item::can_cast(parent.kind())
            || ast::AssocItem::can_cast(parent.kind())
            || ast::ExternItem::can_cast(parent.kind())
        {
            blank.push(range(&parent));
        } else {
            return None;
        }
    }
    if blank.is_empty() {
        return None;
    }
    let mut masked = vec![false; text.len()];
    for (start, end) in blank {
        if let Some(span) = masked.get_mut(start..end) {
            span.fill(true);
        }
    }
    let mut view = String::with_capacity(text.len());
    for (offset, ch) in text.char_indices() {
        if !masked[offset] || ch == '\n' || ch == '\r' {
            view.push(ch);
        } else if ch.is_ascii() {
            view.push(' ');
        } else {
            // No replacement keeps both the byte offsets and the character
            // columns of the text after a wider character.
            return None;
        }
    }
    Some(view)
}

#[cfg(test)]
mod tests;
