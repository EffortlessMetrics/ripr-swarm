//! Parser-backed production-text regions for the Rust source-role
//! authority gate (#3631).
//!
//! The gate scans the production text of every Rust file under
//! `crates/ripr/src`: the whole file minus the interiors of its top-level
//! `#[cfg(test)]` items, so test fixtures and assertions that manipulate
//! source text as data never reach the role-authority pattern scans. This
//! module derives those regions from a real syntax tree
//! (`ra_ap_syntax`, edition 2024) instead of the retired hand-written
//! depth-tracking scanner, which eliminates by construction the scanner's
//! documented edge cases (#3631) plus the fragility family they belong
//! to: under-scans past `else if` initializer chains, over-caught
//! multi-line attributes and doc comments preceding a gated item, braced
//! const-generic arguments confusing depth-0 item detection, and lexer
//! overruns on escaped character literals that silently leaked whole
//! cfg-test modules into production scans (found by the #3631
//! differential run; the retired scanner failed to exempt even its own
//! test module in `xtask/src/main.rs`).
//!
//! Fail-closed direction: a file that does not parse cleanly is scanned
//! verbatim (its cfg-test interiors included) and the fallback is
//! disclosed to the caller, so an unparseable file can only over-report
//! violations — never silently skip them. The retired scanner is not
//! kept as the fallback: an unreachable 600-line lexer with no live
//! callers would be exactly the false-confidence surface this rework
//! removes, and the verbatim fallback's over-catch direction is the safe
//! one for a policy gate.

use ra_ap_syntax::ast::{self, HasAttrs, HasName};
use ra_ap_syntax::{AstNode, AstToken, Edition, SourceFile, SyntaxKind};

/// Production-region result for one Rust source file.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ProductionRegions {
    /// Production text: everything except the interiors of top-level
    /// test-required items (including their attached doc comments and
    /// attribute run), with a newline seam after each removed region so
    /// patterns cannot splice across it.
    pub(crate) text: String,
    /// True when the file did not parse cleanly and `text` is the
    /// verbatim file instead of the parsed complement. Callers disclose
    /// this in the gate report.
    pub(crate) used_verbatim_fallback: bool,
}

/// Production text of one Rust source file, region-aware: parse the file
/// with the real grammar, exempt each top-level item whose attribute run
/// carries `#[cfg(test)]` (the item's full node range, which starts at
/// its first attached doc comment or attribute), and return the
/// complement. Plain-substring pattern matching over the returned text
/// keeps producer exemptions and allowed-site inventories behaving
/// exactly as before.
pub(crate) fn production_text_regions(source: &str) -> ProductionRegions {
    let parse = SourceFile::parse(source, Edition::CURRENT);
    if !parse.errors().is_empty() {
        // Over-catch direction: without a tree the interiors of test
        // items stay in the scan, which can only over-report violations.
        return ProductionRegions {
            text: source.to_string(),
            used_verbatim_fallback: true,
        };
    }
    let mut exempt: Vec<(usize, usize)> = Vec::new();
    for item in parse.tree().syntax().children().filter_map(ast::Item::cast) {
        let gated = item
            .attrs()
            .any(|attr| attribute_text_requires_test(&attr.syntax().text().to_string()));
        if !gated {
            continue;
        }
        let range = item.syntax().text_range();
        exempt.push((usize::from(range.start()), usize::from(range.end())));
    }
    exempt.sort_unstable();

    let mut text = String::with_capacity(source.len());
    let mut cursor = 0usize;
    for (start, end) in exempt {
        if start < cursor || end > source.len() {
            continue;
        }
        text.push_str(&source[cursor..start]);
        // Newline seam: patterns cannot splice across a removed region
        // (the retired scanner kept the same guarantee).
        text.push('\n');
        cursor = end;
    }
    text.push_str(&source[cursor..]);
    ProductionRegions {
        text,
        used_verbatim_fallback: false,
    }
}

/// True when `attr_text` is the exact test gate the retired scanner
/// honored: `#[cfg(test)]`, with comments and whitespace allowed between
/// the tokens (`#[cfg(/* test-only */ test)]` is a gated item). The
/// inner-attribute envelope `#![cfg(test)]` classifies the same way as in
/// the product authority, though it is unreachable from the region walk:
/// inner attributes attach to the source file, never to a top-level item.
/// The wider cfg-predicate families (`all`/`any`/`not`, `cfg_attr`) stay
/// in the product authority `analysis::facts::cfg_predicates`; re-hosting
/// only the honored spelling keeps the exemption inventory identical to
/// the gate's prior behavior (a wider predicate would exempt item
/// interiors the gate has always scanned).
fn attribute_text_requires_test(attr_text: &str) -> bool {
    let mut tokens = significant_tokens(attr_text);
    // Normalize `#![...]` to the outer shape before the spelling table.
    if tokens.get(1).map(String::as_str) == Some("!") {
        tokens.remove(1);
    }
    tokens == CFG_TEST_SPELLING
}

/// The exact token sequence of the honored spelling.
const CFG_TEST_SPELLING: [&str; 7] = ["#", "[", "cfg", "(", "test", ")", "]"];

/// Splits attribute text into significant tokens: identifier runs and
/// single punctuation characters, with whitespace and (nestable) comments
/// skipped. Built for `cfg(...)` predicate bodies, which contain no
/// string literals, so no literal handling is needed.
fn significant_tokens(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        if chars[i] == '/' && chars.get(i + 1) == Some(&'/') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
            let mut depth = 1usize;
            i += 2;
            while i < chars.len() && depth > 0 {
                if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
                    depth += 1;
                    i += 2;
                } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            continue;
        }
        if chars[i].is_alphanumeric() || chars[i] == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            tokens.push(chars[start..i].iter().collect());
            continue;
        }
        tokens.push(chars[i].to_string());
        i += 1;
    }
    tokens
}

/// Out-of-line module files one Rust source file declares at top level,
/// split by whether the declaration is test-gated.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct DeclaredModuleFiles {
    /// Candidate files of `#[cfg(test)] mod name;` declarations, each with
    /// the directory its own child modules live in. A `#[path]` target has
    /// none: Rust resolves its children beside it, among production files.
    pub(crate) test_gated: Vec<(String, Option<String>)>,
    /// Candidate files of every other `mod name;` declaration.
    pub(crate) ordinary: Vec<String>,
    /// An ungated `include!` whose target is not one plain string literal
    /// (`concat!`, `env!`, a macro body): its target is unknown, so a
    /// production file holding one disables every exemption.
    pub(crate) unresolved_include: bool,
}

/// Resolves the top-level `mod name;` declarations of `file` (a
/// repository-relative path) to the files Rust would read for them:
/// `#[path = ".."]` relative to the declaring file's directory, otherwise
/// `<base>/name.rs` and `<base>/name/mod.rs`, where `<base>` is the file's
/// directory for `mod.rs` and the crate roots `src/lib.rs`/`src/main.rs`, and
/// `<dir>/<stem>` for any other file. Test gating honors the same exact `#[cfg(test)]` spelling as
/// [`production_text_regions`]. Declarations nested in inline modules are
/// not resolved (their files then stay fully scanned, the over-report
/// direction), and an unparsed file declares nothing. Other crate roots
/// (`src/bin/**`) and `#[path]`-loaded files are resolved as ordinary
/// non-mod-rs files; the published `src` trees this serves have none.
pub(crate) fn declared_module_files(file: &str, source: &str) -> DeclaredModuleFiles {
    let mut declared = DeclaredModuleFiles::default();
    let parse = SourceFile::parse(source, Edition::CURRENT);
    if !parse.errors().is_empty() {
        return declared;
    }
    let (dir, stem) = match file.rsplit_once('/') {
        Some((dir, name)) => (dir, name.strip_suffix(".rs").unwrap_or(name)),
        None => ("", file.strip_suffix(".rs").unwrap_or(file)),
    };
    let join = |left: &str, right: &str| {
        if left.is_empty() {
            right.to_string()
        } else {
            format!("{left}/{right}")
        }
    };
    // `mod.rs` and the crate roots `src/lib.rs`/`src/main.rs` own their
    // directory; any other file (a nested `lib.rs` too) owns `<dir>/<stem>`.
    let crate_root = matches!(stem, "lib" | "main") && (dir == "src" || dir.ends_with("/src"));
    let base = if stem == "mod" || crate_root {
        dir.to_string()
    } else {
        join(dir, stem)
    };
    for module in parse
        .tree()
        .syntax()
        .children()
        .filter_map(ast::Module::cast)
    {
        let Some(name) = module.name().map(|name| name.text().to_string()) else {
            continue;
        };
        let name = name.strip_prefix("r#").unwrap_or(&name).to_string();
        let explicit_path = module_path_attribute(&module);
        // A `cfg_attr(.., path = "..")` may retarget the module under some
        // configuration; its literal target always feeds the veto (the
        // predicate is not evaluated, the over-report direction).
        if module.item_list().is_none() {
            declared.ordinary.extend(
                cfg_attr_path_targets(&module)
                    .into_iter()
                    .map(|path| normalize_relative(&join(dir, &path))),
            );
        }
        if let Some(items) = module.item_list() {
            // Production declarations inside an ungated inline module still
            // reach files, so they feed the veto (never an exemption).
            if !module_is_test_gated(&module) {
                let mut dirs = vec![join(&base, &name)];
                dirs.extend(explicit_path.map(|path| normalize_relative(&join(dir, &path))));
                dirs.extend(
                    cfg_attr_path_targets(&module)
                        .into_iter()
                        .map(|path| normalize_relative(&join(dir, &path))),
                );
                nested_ordinary_targets(&items, &dirs, &mut declared.ordinary);
            }
            continue;
        }
        let candidates: Vec<(String, Option<String>)> = match explicit_path {
            Some(path) => vec![(normalize_relative(&join(dir, &path)), None)],
            None => {
                let children = join(&base, &name);
                vec![
                    (format!("{children}.rs"), Some(children.clone())),
                    (format!("{children}/mod.rs"), Some(children)),
                ]
            }
        };
        if module_is_test_gated(&module) {
            declared.test_gated.extend(candidates);
        } else {
            declared
                .ordinary
                .extend(candidates.into_iter().map(|(target, _)| target));
        }
    }
    // `include!("..")` splices a file into this one, so an ungated literal
    // target is production-reachable whatever module declares it.
    let (includes, unresolved) = ungated_include_targets(&parse.tree());
    declared.ordinary.extend(
        includes
            .into_iter()
            .map(|path| normalize_relative(&join(dir, &path))),
    );
    declared.unresolved_include = unresolved;
    declared
}

/// Targets of ungated `include!` invocations, and whether any had a target
/// that is not one plain string literal. Token-level, so an invocation in a
/// `macro_rules!` body or another macro's arguments counts, and so does a
/// qualified `std::include!`; string and comment text never matches.
fn ungated_include_targets(tree: &SourceFile) -> (Vec<String>, bool) {
    let mut targets = Vec::new();
    let mut unresolved = false;
    let tokens: Vec<_> = tree
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .collect();
    for (index, token) in tokens.iter().enumerate() {
        if token.text() != "include" || tokens.get(index + 1).map(|t| t.text()) != Some("!") {
            continue;
        }
        let gated = token.parent_ancestors().any(|node| {
            ast::AnyHasAttrs::cast(node).is_some_and(|item| {
                item.attrs()
                    .any(|attr| attribute_text_requires_test(&attr.syntax().text().to_string()))
            })
        });
        if gated {
            continue;
        }
        let opener = tokens.get(index + 2).map(|t| t.text().to_string());
        let literal = tokens.get(index + 3).cloned().and_then(ast::String::cast);
        let closer = tokens.get(index + 4).map(|t| t.text().to_string());
        let plain = matches!(
            (opener.as_deref(), closer.as_deref()),
            (Some("("), Some(")")) | (Some("["), Some("]")) | (Some("{"), Some("}"))
        );
        match literal.and_then(|text| text.value().ok().map(|v| v.to_string())) {
            Some(value) if plain => targets.push(value),
            _ => unresolved = true,
        }
    }
    (targets, unresolved)
}

/// Literal `path = ".."` targets inside the module's `cfg_attr(..)` attributes.
fn cfg_attr_path_targets(module: &ast::Module) -> Vec<String> {
    let mut targets = Vec::new();
    for attr in module.attrs() {
        // Token text, not kinds: the parser gives `cfg_attr` (and may give
        // `path`) contextual-keyword kinds and a dedicated meta node.
        let tokens: Vec<_> = attr
            .syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| !token.kind().is_trivia())
            .collect();
        let is_cfg_attr = tokens
            .iter()
            .find(|token| !matches!(token.text(), "#" | "!" | "["))
            .is_some_and(|token| token.text() == "cfg_attr");
        if !is_cfg_attr {
            continue;
        }
        for window in tokens.windows(3) {
            if window[0].text() == "path"
                && window[1].kind() == SyntaxKind::EQ
                && let Some(value) = ast::String::cast(window[2].clone())
                    .and_then(|text| text.value().ok().map(|v| v.to_string()))
            {
                targets.push(value);
            }
        }
    }
    targets
}

pub(crate) fn module_path_attribute(module: &ast::Module) -> Option<String> {
    module.attrs().find_map(|attr| {
        let ast::Meta::KeyValueMeta(meta) = attr.meta()? else {
            return None;
        };
        if meta.path()?.syntax().text().to_string().trim() != "path" {
            return None;
        }
        let ast::Expr::Literal(literal) = meta.expr()? else {
            return None;
        };
        let ast::LiteralKind::String(text) = literal.kind() else {
            return None;
        };
        text.value().ok().map(|value| value.to_string())
    })
}

fn module_is_test_gated(module: &ast::Module) -> bool {
    module
        .attrs()
        .any(|attr| attribute_text_requires_test(&attr.syntax().text().to_string()))
}

/// Every file an ungated `mod name;` nested in inline modules may load, from
/// each candidate directory of the enclosing inline module (over-reporting
/// only widens the veto). Test-gated nested modules are skipped.
fn nested_ordinary_targets(items: &ast::ItemList, dirs: &[String], out: &mut Vec<String>) {
    for module in items.syntax().children().filter_map(ast::Module::cast) {
        if module_is_test_gated(&module) {
            continue;
        }
        let Some(name) = module.name().map(|name| name.text().to_string()) else {
            continue;
        };
        let name = name.strip_prefix("r#").unwrap_or(&name).to_string();
        let explicit_path = module_path_attribute(&module);
        let cfg_attr_paths = cfg_attr_path_targets(&module);
        let mut inner_dirs = Vec::new();
        for dir in dirs {
            if module.item_list().is_none() {
                out.extend(
                    cfg_attr_paths
                        .iter()
                        .map(|path| normalize_relative(&format!("{dir}/{path}"))),
                );
            }
            let children = normalize_relative(&format!("{dir}/{name}"));
            match &explicit_path {
                Some(path) => {
                    let target = normalize_relative(&format!("{dir}/{path}"));
                    if module.item_list().is_none() {
                        out.push(target);
                    } else {
                        inner_dirs.push(target);
                    }
                }
                None if module.item_list().is_none() => {
                    out.push(format!("{children}.rs"));
                    out.push(format!("{children}/mod.rs"));
                }
                None => {}
            }
            if module.item_list().is_some() {
                inner_dirs.extend(
                    cfg_attr_paths
                        .iter()
                        .map(|path| normalize_relative(&format!("{dir}/{path}"))),
                );
            }
            inner_dirs.push(children);
        }
        if let Some(inner) = module.item_list() {
            nested_ordinary_targets(&inner, &inner_dirs, out);
        }
    }
}

/// Resolves `.`, `..` and `\\` separators of a repository-relative path so a
/// `#[path = "../x.rs"]` target compares equal to the tracked spelling. A
/// path that climbs above the repository root keeps its `..` and so matches
/// no tracked file.
fn normalize_relative(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|last| *last != "..") => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    parts.join("/")
}

/// Out-of-line test files and directories among `sources` (#15193): the file
/// of each top-level `#[cfg(test)] mod name;` declaration that is tracked,
/// and that module's child directory (each prefix ends in `/`). Fail closed:
/// a candidate that an ordinary declaration from a non-candidate file also
/// reaches stays scanned, and so does a directory holding such a target.
pub(crate) fn out_of_line_test_exemptions(
    tracked: &[String],
    sources: &[(String, String)],
) -> (std::collections::BTreeSet<String>, Vec<String>) {
    let tracked: std::collections::BTreeSet<&str> = tracked.iter().map(String::as_str).collect();
    let mut gated: Vec<(String, Option<String>)> = Vec::new();
    let mut ordinary: Vec<(&str, String)> = Vec::new();
    let mut unresolved: Vec<&str> = Vec::new();
    for (file, source) in sources {
        let declared = declared_module_files(file, source);
        if declared.unresolved_include {
            unresolved.push(file.as_str());
        }
        gated.extend(declared.test_gated);
        ordinary.extend(
            declared
                .ordinary
                .into_iter()
                .map(|target| (file.as_str(), target)),
        );
    }
    let mut exempt_files = std::collections::BTreeSet::new();
    // Each exempt child directory with the candidate file that owns it.
    let mut owned_dirs: Vec<(String, String)> = Vec::new();
    for (target, children) in gated {
        if !tracked.contains(target.as_str()) {
            continue;
        }
        if let Some(children) = children {
            owned_dirs.push((target.clone(), format!("{children}/")));
        }
        exempt_files.insert(target);
    }
    // Iterate to a fixpoint: once a file is vetoed, its own declarations are
    // production declarations and its child directory loses its exemption.
    loop {
        let reached: Vec<&String> = ordinary
            .iter()
            .filter(|(declarer, _)| {
                !exempt_files.contains(*declarer)
                    && !owned_dirs
                        .iter()
                        .any(|(_, dir)| declarer.starts_with(dir.as_str()))
            })
            .map(|(_, target)| target)
            .collect();
        let before = (exempt_files.len(), owned_dirs.len());
        exempt_files.retain(|file| !reached.contains(&file));
        owned_dirs.retain(|(owner, dir)| {
            exempt_files.contains(owner)
                && !reached
                    .iter()
                    .any(|target| target.starts_with(dir.as_str()))
        });
        // A production file with an `include!` of unknown target could
        // reach any file: fail closed and exempt nothing.
        let unresolved_in_production = unresolved.iter().any(|declarer| {
            !exempt_files.contains(*declarer)
                && !owned_dirs
                    .iter()
                    .any(|(_, dir)| declarer.starts_with(dir.as_str()))
        });
        if unresolved_in_production {
            return (std::collections::BTreeSet::new(), Vec::new());
        }
        if (exempt_files.len(), owned_dirs.len()) == before {
            break;
        }
    }
    let mut exempt_dirs: Vec<String> = owned_dirs.into_iter().map(|(_, dir)| dir).collect();
    exempt_dirs.dedup();
    (exempt_files, exempt_dirs)
}

#[cfg(test)]
mod production_text_regions_tests {
    use super::production_text_regions;

    fn scanned(text: &str) -> String {
        let regions = production_text_regions(text);
        assert!(
            !regions.used_verbatim_fallback,
            "test fixture must parse cleanly"
        );
        regions.text
    }

    #[test]
    fn production_only_file_is_returned_verbatim() {
        let text = "pub fn a(path: &str) -> bool {\n    path.contains(\"/tests/\")\n}\n";
        assert_eq!(scanned(text), text);
    }

    #[test]
    fn production_after_a_leading_test_module_is_scanned() {
        // The #3534 blind-spot shape: the gated item sits first, so the
        // earlier first-item truncation hid everything below it.
        let text = "#[cfg(test)]\nmod tests {\n    fn t() {\n        let _ = path.contains(\"/tests/\");\n    }\n}\n\npub fn later(path: &str) -> bool {\n    path.contains(\"/tests/\")\n}\n";
        let scanned = scanned(text);
        assert!(scanned.contains("pub fn later"));
        assert!(scanned.contains("path.contains(\"/tests/\")"));
        assert!(!scanned.contains("fn t()"));
    }

    #[test]
    fn production_before_a_test_module_stays_scanned() {
        let text = "pub fn early(path: &str) -> bool {\n    path.ends_with(\"_test.rs\")\n}\n\n#[cfg(test)]\nmod tests {\n    fn t() {\n        let _ = path.ends_with(\"_test.rs\");\n    }\n}\n";
        let scanned = scanned(text);
        assert!(scanned.contains("pub fn early"));
        assert!(scanned.contains("path.ends_with(\"_test.rs\")"));
        assert!(!scanned.contains("fn t()"));
    }

    #[test]
    fn gated_declaration_exempts_only_the_declaration() {
        // `analysis/mod.rs` shape: a gated `mod name;` declaration with
        // production module declarations after it.
        let text = "mod facts;\n#[cfg(test)]\nmod source_role_corpus;\nmod summary;\npub fn rest(path: &str) -> bool {\n    path.contains(\"/tests/\")\n}\n";
        let scanned = scanned(text);
        assert!(scanned.contains("mod facts;"));
        assert!(scanned.contains("mod summary;"));
        assert!(scanned.contains("path.contains(\"/tests/\")"));
        assert!(!scanned.contains("source_role_corpus"));
    }

    #[test]
    fn gated_free_function_is_exempt_in_full() {
        // The gated helper's body is the only `/tests/` occurrence, so a
        // leak of that body would surface as the denied spelling here.
        let text = "pub fn early() -> bool { true }\n\n#[cfg(test)]\nfn gated() {\n    let secret = path.contains(\"/tests/\");\n}\n\npub fn last(path: &str) -> bool {\n    path.ends_with(\"_test.rs\")\n}\n";
        let scanned = scanned(text);
        assert!(scanned.contains("pub fn early"));
        assert!(scanned.contains("pub fn last"));
        assert!(scanned.contains("path.ends_with(\"_test.rs\")"));
        assert!(!scanned.contains("fn gated"));
        assert!(!scanned.contains("/tests/"));
    }

    #[test]
    fn gated_function_signature_parens_do_not_end_the_item() {
        // The item range runs to the body's closing brace, so the body
        // stays exempt regardless of brackets in the signature.
        let text = "#[cfg(test)]\nfn gated(x: [u8; 2]) {\n    let secret = path.contains(\"/tests/\");\n}\n\npub fn last() -> bool { true }\n";
        let scanned = scanned(text);
        assert!(scanned.contains("pub fn last"));
        assert!(!scanned.contains("fn gated"));
        assert!(!scanned.contains("/tests/"));
    }

    #[test]
    fn cfg_test_inside_a_production_array_stays_in_production_text() {
        // Only top-level gated items are exempt; an attributed element
        // inside a module-level array initializer is not a top-level item
        // and its text stays in the scan.
        let text = "pub const GATED: [&str; 1] = &[\n    #[cfg(test)]\n    \"inside\",\n];\n\npub fn later() -> bool { true }\n";
        let scanned = scanned(text);
        assert!(scanned.contains("inside"));
        assert!(scanned.contains("pub fn later"));
    }

    #[test]
    fn production_between_two_gated_items_is_scanned() {
        let text = "#[cfg(test)]\nmod a { fn ta() {} }\n\npub fn mid() -> bool { true }\n\n#[cfg(test)]\nmod b { fn tb() {} }\n\npub fn last() -> bool { true }\n";
        let scanned = scanned(text);
        assert!(scanned.contains("pub fn mid"));
        assert!(scanned.contains("pub fn last"));
        assert!(!scanned.contains("fn ta"));
        assert!(!scanned.contains("fn tb"));
    }

    #[test]
    fn nested_braces_inside_a_test_module_stay_exempt() {
        let text = "#[cfg(test)]\nmod tests {\n    mod inner {\n        fn t() {\n            if x {\n                let _ = path.starts_with(\"tests\");\n            }\n        }\n    }\n}\n\npub fn later(path: &str) -> bool {\n    path.starts_with(\"tests\")\n}\n";
        let scanned = scanned(text);
        assert!(scanned.contains("pub fn later"));
        assert!(scanned.contains("path.starts_with(\"tests\")"));
        assert!(!scanned.contains("fn t()"));
        assert!(!scanned.contains("mod inner"));
    }

    #[test]
    fn brace_strings_inside_a_test_module_do_not_end_the_exemption() {
        let text = "#[cfg(test)]\nmod tests {\n    fn t() {\n        let braces = \"}{{{\";\n    }\n}\n\npub fn later() -> bool { true }\n";
        let scanned = scanned(text);
        assert!(scanned.contains("pub fn later"));
        assert!(!scanned.contains("fn t()"));
    }

    #[test]
    fn brace_strings_in_production_do_not_shift_depth() {
        let text = "pub fn render() -> &'static str {\n    \"}{\"\n}\n\n#[cfg(test)]\nmod tests {\n    fn t() { let _ = \"x\"; }\n}\n\npub fn later() -> bool { true }\n";
        let scanned = scanned(text);
        assert!(scanned.contains("pub fn render"));
        assert!(scanned.contains("pub fn later"));
        assert!(!scanned.contains("fn t()"));
    }

    #[test]
    fn raw_strings_with_hashes_keep_depth() {
        let text = "#[cfg(test)]\nmod tests {\n    fn t() {\n        let raw = r#\" { } \"#;\n        let raw2 = r\" } \";\n    }\n}\n\npub fn later() -> bool { true }\n";
        let scanned = scanned(text);
        assert!(scanned.contains("pub fn later"));
        assert!(!scanned.contains("fn t()"));
    }

    #[test]
    fn byte_and_c_raw_strings_with_hashes_keep_depth() {
        let text = "#[cfg(test)]\nmod tests {\n    fn t() {\n        let a = br#\" { } \"#;\n        let b = cr#\" { } \"#;\n        let c = br#\" q \" z { \"#;\n        let d = b\"{ }\";\n        let e = c\"{ }\";\n    }\n}\n\npub fn later() -> bool { true }\n";
        let scanned = scanned(text);
        assert!(scanned.contains("pub fn later"));
        assert!(!scanned.contains("fn t()"));
    }

    #[test]
    fn char_literals_and_lifetimes_keep_depth() {
        let text = "#[cfg(test)]\nmod tests {\n    fn t() {\n        let _ = ('{', '}');\n    }\n}\n\npub fn later(path: &'static str) -> char {\n    '{'\n}\n";
        let scanned = scanned(text);
        assert!(scanned.contains("pub fn later"));
        assert!(scanned.contains("path: &'static str"));
        assert!(!scanned.contains("fn t()"));
    }

    #[test]
    fn cfg_test_spelling_in_comments_or_strings_does_not_exempt() {
        let text = "pub fn doc() -> bool {\n    // a line mentioning #[cfg(test)]\n    /* block #[cfg(test)] comment */\n    let s = \"#[cfg(test)]\";\n    true\n}\n\npub fn later() -> bool { true }\n";
        let scanned = scanned(text);
        assert!(scanned.contains("pub fn doc"));
        assert!(scanned.contains("pub fn later"));
    }

    #[test]
    fn indented_cfg_test_items_stay_in_production_text() {
        // Only top-level gated items are exempt; a nested cfg(test) item
        // inside a production function body stays in the scanned text,
        // matching the earlier first-item boundary policy.
        let text =
            "pub fn wrapper() {\n    #[cfg(test)]\n    mod inner {\n        fn t() {}\n    }\n}\n";
        let scanned = scanned(text);
        assert!(scanned.contains("mod inner"));
    }

    #[test]
    fn gated_items_with_extra_attributes_stay_exempt() {
        let text = "pub fn early() -> bool { true }\n\n#[cfg(test)]\n#[expect(clippy::duck)]\nmod tests {\n    fn t() {\n        let _ = path.contains(\"/tests/\");\n    }\n}\n\npub fn last(path: &str) -> bool {\n    path.contains(\"/tests/\")\n}\n";
        let scanned = scanned(text);
        assert!(scanned.contains("pub fn early"));
        assert!(scanned.contains("pub fn last"));
        assert!(!scanned.contains("fn t()"));
    }

    #[test]
    fn test_module_body_strings_do_not_leak_into_production_text() {
        // Repo-shaped case: test code legitimately quotes test-path
        // strings; those must stay inside the exempt region.
        let text = "pub fn early() -> bool { true }\n\n#[cfg(test)]\nmod tests {\n    fn t() {\n        assert!(fixture.ends_with(\"_test.rs\"));\n        assert!(fixture.starts_with(\"tests\"));\n    }\n}\n";
        let scanned = scanned(text);
        assert!(scanned.contains("pub fn early"));
        assert!(!scanned.contains("_test.rs"));
        assert!(!scanned.contains("starts_with(\"tests"));
    }

    #[test]
    fn preceding_doc_attribute_is_removed_with_the_gated_item() {
        // A doc attribute carrying a denied pattern before a gated module
        // belongs to the exempt item, not production text.
        let text = "#[doc = r#\"path.contains(\"/tests/\")\"# ]
#[cfg(test)]
mod tests {
}

pub fn later() {}
";
        let scanned = scanned(text);
        assert!(!scanned.contains("/tests/"), "{scanned}");
        assert!(scanned.contains("pub fn later()"));
    }

    #[test]
    fn multiline_attribute_and_block_doc_are_exempt_with_the_item() {
        // #3631 edge case 2: the retired scanner trimmed attribute/doc
        // runs line by line, so multi-line attributes and block docs
        // preceding a gated item leaked into production scans. The item
        // node starts at its first attached doc comment, so the parser
        // exempts the whole attached run.
        let text = "/** block doc\n * with path.contains(\"/tests/\") inside */\n#[doc = \"multi\nline with contains(\\\"/tests/\\\") too\"]\n#[cfg(test)]\nmod tests {\n}\n\npub fn later() {}\n";
        let scanned = scanned(text);
        assert!(!scanned.contains("/tests/"), "{scanned}");
        assert!(scanned.contains("pub fn later()"));
    }

    #[test]
    fn inner_file_doc_stays_in_production_text() {
        // `//!` docs attach to the source file, not to an item; they stay
        // in production text exactly as before.
        let text = "//! crate docs mentioning #[cfg(test)]\n\npub fn later() -> bool { true }\n";
        let scanned = scanned(text);
        assert!(scanned.contains("crate docs"));
        assert!(scanned.contains("pub fn later"));
    }

    #[test]
    fn escaped_char_literal_before_a_gated_item_does_not_leak_the_module() {
        // Found by the #3631 differential run: the retired scanner's
        // char-literal ender overshot `'\\'`, swallowed the following
        // source, and leaked whole cfg-test modules into production scans.
        let text = "pub fn normalize(id: &str) -> String {\n    id.replace('\\\\', \"/\")\n}\n\n#[cfg(test)]\nmod tests {\n    fn t() {}\n}\n\npub fn later() -> bool { true }\n";
        let scanned = scanned(text);
        assert!(scanned.contains("pub fn normalize"));
        assert!(!scanned.contains("fn t()"));
        assert!(scanned.contains("pub fn later"));
    }

    #[test]
    fn else_if_initializer_chain_does_not_bail_to_end_of_file() {
        // #3631 edge case 1: the retired scanner bailed to end-of-file on
        // `else if` chains in a gated initializer, under-scanning every
        // later production region in the file. The item node ends at its
        // own `;`.
        let text = "#[cfg(test)]\nconst X: &str = if true {\n    \"\"\n} else if false {\n    r#\"path.contains(\"/tests/\")\"#\n} else {\n    \"\"\n};\n\npub fn later() -> bool { true }\n";
        let scanned = scanned(text);
        assert!(!scanned.contains("/tests/"), "{scanned}");
        assert!(scanned.contains("pub fn later"));
        assert!(!scanned.contains("const X"), "{scanned}");
    }

    #[test]
    fn braced_const_generic_default_does_not_confuse_item_detection() {
        // #3631 edge case 3: brace depth inside generic argument lists
        // (`= { 1 + 1 }`) confused the retired depth-0 item detection.
        let text = "#[cfg(test)]\nstruct Wrapper<const N: usize = { 1 + 1 }> {\n    value: [u8; N],\n}\n\npub fn later(path: &str) -> bool {\n    path.contains(\"/tests/\")\n}\n";
        let scanned = scanned(text);
        assert!(scanned.contains("pub fn later"));
        assert!(scanned.contains("path.contains(\"/tests/\")"));
        assert!(!scanned.contains("Wrapper"), "{scanned}");
    }

    #[test]
    fn newline_seam_prevents_pattern_splicing_across_a_removed_item() {
        // Same guarantee the retired scanner carried: after a removed
        // region the output carries a newline seam, so text cannot join
        // directly across it even when the source packs items onto one
        // line.
        let text = "fn a() {}#[cfg(test)] mod tests {}fn b() {}\n";
        let scanned = scanned(text);
        assert_eq!(scanned, "fn a() {}\nfn b() {}\n");
    }

    #[test]
    fn unparseable_file_falls_back_to_verbatim_scan() {
        let text = "pub fn broken( {\n#[cfg(test)]\nmod tests {\n";
        let regions = production_text_regions(text);
        assert!(regions.used_verbatim_fallback);
        assert_eq!(regions.text, text);
    }
}

#[cfg(test)]
mod cfg_test_spelling_tests {
    use super::attribute_text_requires_test;

    #[test]
    fn honored_spellings_require_test() {
        for spelling in [
            "#[cfg(test)]",
            "#[cfg( test )]",
            "#[\ncfg(\n test )\n]",
            "#[cfg(/* test-only */ test)]",
            "#![cfg(test)]",
        ] {
            assert!(
                attribute_text_requires_test(spelling),
                "{spelling} must gate on test"
            );
        }
    }

    #[test]
    fn lookalike_spellings_do_not_require_test() {
        for spelling in [
            "#[cfg(test_support)]",
            "#[cfg(tests)]",
            "#[cfg(all(test))]",
            "#[cfg(unix)]",
            "#[cfg(feature = \"test\")]",
            "#[cfg_attr(test, allow(dead_code))]",
            "#[allow(test)]",
            "#[expect(clippy::duck)]",
            "#[doc = \"cfg(test)\"]",
            "/// cfg(test)",
            "#[cfg]",
            "#[cfg(test",
        ] {
            assert!(
                !attribute_text_requires_test(spelling),
                "{spelling} must not gate on test"
            );
        }
    }

    mod declared_module_files_tests {
        use super::super::declared_module_files;

        #[test]
        fn a_cfg_test_declaration_names_its_file_and_child_directory() {
            let declared = declared_module_files(
                "crates/ripr/src/output/foo.rs",
                "pub fn a() {}\n#[cfg(test)]\nmod tests;\nmod real;\n",
            );
            assert_eq!(
                declared.test_gated,
                vec![
                    (
                        "crates/ripr/src/output/foo/tests.rs".to_string(),
                        Some("crates/ripr/src/output/foo/tests".to_string())
                    ),
                    (
                        "crates/ripr/src/output/foo/tests/mod.rs".to_string(),
                        Some("crates/ripr/src/output/foo/tests".to_string())
                    ),
                ]
            );
            assert_eq!(
                declared.ordinary,
                vec![
                    "crates/ripr/src/output/foo/real.rs".to_string(),
                    "crates/ripr/src/output/foo/real/mod.rs".to_string(),
                ]
            );
        }

        #[test]
        fn a_mod_rs_owner_resolves_beside_itself() {
            let declared =
                declared_module_files("crates/ripr/src/lsp/mod.rs", "#[cfg(test)]\nmod tests;\n");
            assert_eq!(
                declared.test_gated.first().map(|(file, _)| file.as_str()),
                Some("crates/ripr/src/lsp/tests.rs")
            );
        }

        #[test]
        fn a_path_target_resolves_from_the_declaring_directory_without_children() {
            let declared = declared_module_files(
                "crates/ripr/src/output/mod.rs",
                "#[cfg(test)]\n#[path = \"x_tests.rs\"]\nmod tests;\n",
            );
            assert_eq!(
                declared.test_gated,
                vec![("crates/ripr/src/output/x_tests.rs".to_string(), None)]
            );
        }

        #[test]
        fn ungated_include_and_cfg_attr_path_targets_feed_the_veto() {
            let declared = declared_module_files(
                "crates/ripr/src/a.rs",
                "include!(\"a/tests.rs\");\n#[cfg(test)]\nmod gated {\n    include!(\"a/gated.rs\");\n}\n#[cfg(test)]\nfn gated_fn() { include!(\"a/gated_fn.rs\"); }\n#[cfg_attr(feature = \"x\", path = \"a/alt.rs\")]\nmod other;\nmod inner {\n    #[cfg_attr(unix, path = \"deep.rs\")]\n    mod leaf;\n}\n",
            );
            for target in [
                "crates/ripr/src/a/tests.rs",
                "crates/ripr/src/a/alt.rs",
                "crates/ripr/src/a/inner/deep.rs",
            ] {
                assert!(
                    declared.ordinary.iter().any(|t| t == target),
                    "{target} missing: {declared:?}"
                );
            }
            for target in [
                "crates/ripr/src/a/gated.rs",
                "crates/ripr/src/a/gated_fn.rs",
            ] {
                assert!(
                    !declared.ordinary.iter().any(|t| t == target),
                    "{target} wrongly vetoed: {declared:?}"
                );
            }
        }

        #[test]
        fn only_the_exact_cfg_test_spelling_gates_and_inline_or_nested_decls_are_ignored() {
            let declared = declared_module_files(
                "crates/ripr/src/a.rs",
                "#[cfg(all(test, unix))]\nmod unix_tests;\n#[cfg(test)]\nmod inline {}\nmod outer {\n    #[cfg(test)]\n    mod tests;\n}\n",
            );
            assert!(declared.test_gated.is_empty(), "{declared:?}");
            assert_eq!(
                declared.ordinary,
                vec![
                    "crates/ripr/src/a/unix_tests.rs".to_string(),
                    "crates/ripr/src/a/unix_tests/mod.rs".to_string(),
                ]
            );
        }

        #[test]
        fn crate_roots_own_their_directory_but_a_nested_lib_rs_does_not() {
            let root =
                declared_module_files("crates/ripr/src/lib.rs", "#[cfg(test)]\nmod tests;\n");
            assert_eq!(
                root.test_gated.first().map(|(file, _)| file.as_str()),
                Some("crates/ripr/src/tests.rs")
            );
            let nested =
                declared_module_files("crates/ripr/src/a/main.rs", "#[cfg(test)]\nmod r#tests;\n");
            assert_eq!(
                nested.test_gated.first().map(|(file, _)| file.as_str()),
                Some("crates/ripr/src/a/main/tests.rs")
            );
        }

        #[test]
        fn a_production_declaration_vetoes_a_test_exemption() {
            let tracked: Vec<String> = [
                "src/a.rs",
                "src/a/tests.rs",
                "src/a/tests/helper.rs",
                "src/b.rs",
                "src/c.rs",
                "src/c/tests.rs",
                "src/c/tests/shared.rs",
                "src/d.rs",
                "src/d/tests.rs",
            ]
            .iter()
            .map(|file| file.to_string())
            .collect();
            let source = |file: &str, text: &str| (file.to_string(), text.to_string());
            let sources = vec![
                source("src/a.rs", "#[cfg(test)]\nmod tests;\n"),
                // A child the test file itself declares stays exempt.
                source("src/a/tests.rs", "mod helper;\n"),
                source("src/c.rs", "#[cfg(test)]\nmod tests;\n"),
                // Production code reaching into c's test directory vetoes it.
                source("src/b.rs", "#[path = \"c/tests/shared.rs\"]\nmod shared;\n"),
            ];
            let (files, dirs) = super::super::out_of_line_test_exemptions(&tracked, &sources);
            assert!(files.contains("src/a/tests.rs"), "{files:?}");
            assert!(files.contains("src/c/tests.rs"), "{files:?}");
            assert_eq!(dirs, vec!["src/a/tests/".to_string()]);

            // An untracked target is never exempted.
            let (files, _) = super::super::out_of_line_test_exemptions(
                &["src/a.rs".to_string()],
                &[source("src/a.rs", "#[cfg(test)]\nmod tests;\n")],
            );
            assert!(files.is_empty(), "{files:?}");

            // A production declaration of the test file itself vetoes it.
            let (files, _) = super::super::out_of_line_test_exemptions(
                &tracked,
                &[
                    source("src/a.rs", "#[cfg(test)]\nmod tests;\n"),
                    source("src/b.rs", "#[path = \"a/tests.rs\"]\nmod shared;\n"),
                ],
            );
            assert!(!files.contains("src/a/tests.rs"), "{files:?}");

            // The veto cascades: the vetoed file's own child declarations are
            // production ones, so its child directory is scanned too.
            let (files, dirs) = super::super::out_of_line_test_exemptions(
                &tracked,
                &[
                    source("src/a.rs", "#[cfg(test)]\nmod tests;\n"),
                    source(
                        "src/a/tests.rs",
                        "mod helper;\n#[path = \"../d/tests.rs\"]\nmod reused;\n",
                    ),
                    source("src/b.rs", "#[path = \"a/tests.rs\"]\nmod shared;\n"),
                    source("src/d.rs", "#[cfg(test)]\nmod tests;\n"),
                ],
            );
            assert!(!files.contains("src/a/tests.rs"), "{files:?}");
            // ...and a test file it reaches is production-reachable as well.
            assert!(!files.contains("src/d/tests.rs"), "{files:?}");
            assert!(dirs.is_empty(), "{dirs:?}");

            // A production declaration nested in an inline module vetoes too.
            let (files, _) = super::super::out_of_line_test_exemptions(
                &tracked,
                &[
                    source("src/a.rs", "#[cfg(test)]\nmod tests;\n"),
                    source(
                        "src/b.rs",
                        "mod inner {\n    #[path = \"../../a/tests.rs\"]\n    mod shared;\n}\n",
                    ),
                ],
            );
            assert!(!files.contains("src/a/tests.rs"), "{files:?}");
            // ...but one inside a test-gated inline module does not.
            let (files, _) = super::super::out_of_line_test_exemptions(
                &tracked,
                &[
                    source("src/a.rs", "#[cfg(test)]\nmod tests;\n"),
                    source(
                        "src/b.rs",
                        "#[cfg(test)]\nmod inner {\n    #[path = \"../../a/tests.rs\"]\n    mod shared;\n}\n",
                    ),
                ],
            );
            assert!(files.contains("src/a/tests.rs"), "{files:?}");

            // A production `include!` or `cfg_attr` path of the test file
            // vetoes it; a test-gated `include!` keeps the exemption.
            for (text, exempt) in [
                ("include!(\"a/tests.rs\");\n", false),
                (
                    "#[cfg_attr(unix, path = \"a/tests.rs\")]\nmod shared;\n",
                    false,
                ),
                (
                    "#[cfg(test)]\nmod t {\n    include!(\"a/tests.rs\");\n}\n",
                    true,
                ),
                ("fn f() { std::include!(\"a/tests.rs\"); }\n", false),
                (
                    "macro_rules! m { () => { include!(\"a/tests.rs\"); } }\n",
                    false,
                ),
                // An unknown target fails closed: nothing is exempt.
                ("include!(concat!(\"a/\", \"tests.rs\"));\n", false),
                ("const S: &str = \"include!(x)\";\n// include!(y)\n", true),
                (
                    "#[cfg_attr(unix, path = \"a\")]\nmod m {\n    mod tests;\n}\n",
                    false,
                ),
            ] {
                let (files, _) = super::super::out_of_line_test_exemptions(
                    &tracked,
                    &[
                        source("src/a.rs", "#[cfg(test)]\nmod tests;\n"),
                        source("src/b.rs", text),
                    ],
                );
                assert_eq!(
                    files.contains("src/a/tests.rs"),
                    exempt,
                    "{text}: {files:?}"
                );
            }

            // A `..` path is normalized before the veto compares it.
            let (files, dirs) = super::super::out_of_line_test_exemptions(
                &tracked,
                &[
                    source("src/a.rs", "#[cfg(test)]\nmod tests;\n"),
                    source("src/c.rs", "#[path = \"./x/../a/tests.rs\"]\nmod shared;\n"),
                ],
            );
            assert!(!files.contains("src/a/tests.rs"), "{files:?}");
            assert!(dirs.is_empty(), "{dirs:?}");
        }

        #[test]
        fn an_unparsed_file_declares_nothing() {
            let declared =
                declared_module_files("crates/ripr/src/a.rs", "#[cfg(test)]\nmod tests;\nfn (");
            assert_eq!(declared, super::super::DeclaredModuleFiles::default());
        }
    }
}
