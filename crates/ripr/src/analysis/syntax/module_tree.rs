//! Module-tree edges one Rust file declares (#4435).
//!
//! The diff seeding authority needs to know whether a changed file is part of
//! any Cargo target's module tree. This producer reports, for one file, the
//! out-of-line edges rustc would follow from it: `mod name;` (default
//! resolution, including declarations nested in inline modules), top-level
//! `#[path = "..."] mod name;`, and literal `include!("...")`.
//!
//! Anything that could add an edge this scan cannot resolve makes the scan
//! incomplete instead of silently dropping it:
//!
//! - a parse error, or a source over the nesting budget;
//! - a `#[path]` that is not one plain string literal, or is introduced
//!   through `cfg_attr`;
//! - a `#[path]` on an inline module, or on an out-of-line declaration
//!   nested in one (the directory rules there differ and are not modeled);
//! - an out-of-line `mod name;` outside the item tree (inside a function);
//! - a `mod` keyword or an `include` inside a macro token tree (`cfg_if!`,
//!   `macro_rules!`), where edges only exist after expansion;
//! - any other item-position macro call (a dependency's macro can expand to
//!   `mod name;`), except std's `thread_local!` and `compile_error!`;
//! - any macro call inside a body other than a std macro that cannot emit
//!   items: a statement macro, or a block expression a macro returns, can
//!   declare `#[path = "..."] mod name;` inside a function;
//! - a non-literal `include!`, including the generated-code shape that
//!   names `OUT_DIR` (build output can declare `#[path]` modules).
//!
//! A `mod` item gated by a `#[cfg]` no build satisfies (`#[cfg(any())]`),
//! directly or through an enclosing inline module, declares nothing: rustc
//! strips it before loading a file for it (#15877).
//!
//! An incomplete scan never proves a file unreachable; the consumer keeps its
//! layout rule for that package.
//!
//! A top-level `mod name;` whose `#[path]` is unresolved still reports the
//! literal targets it spells (`cfg_attr(unix, path = "unix.rs")`), so the
//! consumer can name a changed file that only such a declaration reaches.

use ra_ap_syntax::{
    AstNode, SyntaxKind,
    ast::{self, HasAttrs, HasName},
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use super::nesting::parse_clean_source_file;
use super::ra::{
    include_literal_path_from_macro_call, include_macro_callee_is_include,
    parse_rust_string_literal, path_target_from_attributes,
};
use crate::analysis::facts::ModulePathTarget;
use crate::analysis::facts::cfg_predicates::{attribute_disables_every_build, rust_ident_name};

/// Std item-position macros whose expansion cannot declare a module.
/// Compared after any `std::`/`core::` prefix is dropped.
pub(super) const ITEM_MACROS_WITHOUT_MODULES: [&str; 2] = ["thread_local", "compile_error"];

/// Std macros that expand to an expression or statement with no item in it,
/// so their calls inside a body cannot declare a module. Compared after any
/// `std::`/`core::`/`alloc::` prefix is dropped. A dependency macro that
/// shadows one of these names is not modeled.
const BODY_MACROS_WITHOUT_MODULES: [&str; 35] = [
    "assert",
    "assert_eq",
    "assert_matches",
    "assert_ne",
    "cfg",
    "column",
    "compile_error",
    "concat",
    "dbg",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "env",
    "eprint",
    "eprintln",
    "file",
    "format",
    "format_args",
    "include_bytes",
    "include_str",
    "line",
    "matches",
    "module_path",
    "option_env",
    "panic",
    "print",
    "println",
    "stringify",
    "thread_local",
    "todo",
    "unimplemented",
    "unreachable",
    "vec",
    "write",
    "writeln",
];

/// One out-of-line module-tree edge declared by a Rust file.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum RustModuleTreeEdge {
    /// `mod name;` with default resolution. `inline` names the enclosing
    /// inline modules, outermost first (`mod a { mod b; }` → `["a"]`).
    Default { inline: Vec<String>, name: String },
    /// Top-level `#[path = "..."] mod name;`, relative to the declaring
    /// file's directory.
    Path(PathBuf),
    /// Item-level `#[path = "..."] mod name;` inside one or more inline
    /// modules. rustc resolves the literal below the directory those
    /// modules own: the declaring file's module directory, then each inline
    /// module name (#19984). Unlike `BlockPath`, the loaded file's tests
    /// are ordinary module tests libtest runs.
    InlinePath { inline: Vec<String>, path: PathBuf },
    /// `#[path = "..."] mod name;` outside the item tree (function body,
    /// `const` block, …). The file compiles but libtest never runs tests in
    /// the loaded module. `inline` names the inline modules that enclose the
    /// block, outermost first: rustc resolves the path below the directory
    /// those modules own, not beside the declaring file (#19984).
    BlockPath { inline: Vec<String>, path: PathBuf },
    /// `include!("...")`, relative to the including file's directory.
    Include(PathBuf),
    /// Out-of-line `mod name;` whose `#[path]` target is unresolved (a
    /// `cfg_attr` path, duplicate or non-literal `#[path]`). `candidates`
    /// are the literal `path = "..."` targets its attributes spell, relative
    /// to the declaring file's directory; empty when there are none, or when
    /// the declaration sits in an inline module. `default_applies` is true
    /// when every path is conditional (`cfg_attr`): one that does not apply
    /// leaves default resolution of `name`. `line` is the `mod` token's
    /// 1-based line. Always accompanies an incomplete scan.
    UnresolvedPath {
        inline: Vec<String>,
        name: String,
        line: usize,
        candidates: Vec<PathBuf>,
        default_applies: bool,
    },
}

/// The module-tree edges of one file and whether the scan saw every edge.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct RustModuleTreeScan {
    pub(crate) edges: Vec<RustModuleTreeEdge>,
    pub(crate) complete: bool,
    /// Whether the scan saw every edge outside function bodies: `complete`
    /// except that a body macro call, which can only declare a module
    /// local to its function, is not counted. Crate-level module
    /// ownership (`call_identity`) reads this one.
    pub(crate) items_complete: bool,
    /// Whether the scan saw every module the file can declare at its own
    /// top level: `items_complete`, or incomplete only for item macros
    /// inside inline modules, which expand inside the module that holds
    /// them and so add no top-level name (#20729).
    #[serde(default)]
    pub(crate) root_modules_complete: bool,
    /// The top-level inline module around each item macro the scan could
    /// not expand. The macro may declare file modules under that name, so
    /// a reader of `root_modules_complete` counts the name as declared
    /// (#20729).
    #[serde(default)]
    pub(crate) macro_module_roots: Vec<String>,
}

/// Upper bound on the key text (plus a charge per edge) the scan memo keeps. The cargo pin
/// holds about 36 MB of distinct sources; a quarter of that keeps the memo
/// well under the peak-RSS noise while still covering most repeats (#9794).
const SCAN_MEMO_KEY_BYTES: usize = 8 * 1024 * 1024;

/// Rough heap bytes charged per stored edge against the budget.
const SCAN_MEMO_EDGE_BYTES: usize = 128;

/// A source larger than this is scanned without being memoized, so one
/// generated file cannot spend the whole key budget.
const SCAN_MEMO_MAX_TEXT_BYTES: usize = 256 * 1024;

#[derive(Default)]
struct ScanMemo {
    scans: HashMap<Box<str>, RustModuleTreeScan>,
    key_bytes: usize,
}

static SCAN_MEMO: Mutex<Option<ScanMemo>> = Mutex::new(None);

/// Scans one Rust source text for its module-tree edges.
///
/// The scan is a pure function of `text`, and the module graph, the
/// call-identity owner lookup and the facts build each ask it about the same
/// file, so repeats of an exact text return the earlier result without a
/// second parse. The memo is keyed by the full text (equality, never a hash)
/// and keeps only the tiny scan result plus the key; when the key budget is
/// spent the memo starts over, so a long-lived editor process stays bounded.
pub(crate) fn rust_module_tree_scan(text: &str) -> RustModuleTreeScan {
    if text.len() > SCAN_MEMO_MAX_TEXT_BYTES {
        return scan_module_tree(text);
    }
    if let Some(found) = scan_memo_lookup(text) {
        return found;
    }
    let scan = scan_module_tree(text);
    scan_memo_insert(text, &scan);
    scan
}

/// The module-tree edges of `text`, for a caller that reads only the edges
/// and not whether the scan is complete.
///
/// Every edge comes from a `mod` item or an `include!` call written in the
/// file, so a text that spells neither the word `mod` nor `include` has no
/// edge and is answered without a parse (about half the files of a large
/// workspace, #13738). Any other text is read by
/// `scan`, which answers as [`rust_module_tree_scan`] does.
pub(crate) fn rust_module_tree_edges(
    text: &str,
    scan: impl FnOnce(&str) -> RustModuleTreeScan,
) -> Vec<RustModuleTreeEdge> {
    if !may_spell_module_tree_edge(text) {
        return Vec::new();
    }
    scan(text).edges
}

/// Whether `text` spells `include` anywhere, or `mod` with no ASCII
/// identifier byte on either side. The `mod` keyword and an `include!`
/// callee are tokens the lexer cannot produce from any other spelling, so
/// this over-approximates the files [`scan_module_tree`] finds an edge in:
/// a comment, a string or a longer path segment that spells the word only
/// costs the parse it had before. A non-ASCII neighbour counts as a
/// boundary, which again only costs a parse.
fn may_spell_module_tree_edge(text: &str) -> bool {
    if text.contains("include") {
        return true;
    }
    let bytes = text.as_bytes();
    let is_ident = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    text.match_indices("mod").any(|(at, _)| {
        let before = at.checked_sub(1).and_then(|index| bytes.get(index));
        let after = bytes.get(at + 3);
        !before.is_some_and(|byte| is_ident(*byte)) && !after.is_some_and(|byte| is_ident(*byte))
    })
}

fn scan_memo_lookup(text: &str) -> Option<RustModuleTreeScan> {
    let guard = SCAN_MEMO.lock().unwrap_or_else(PoisonError::into_inner);
    guard.as_ref()?.scans.get(text).cloned()
}

fn scan_memo_insert(text: &str, scan: &RustModuleTreeScan) {
    let mut guard = SCAN_MEMO.lock().unwrap_or_else(PoisonError::into_inner);
    let memo = guard.get_or_insert_with(ScanMemo::default);
    // The key text plus a rough charge per edge, so a text that declares
    // thousands of modules cannot hold several times the stated budget.
    let cost = text.len() + scan.edges.len() * SCAN_MEMO_EDGE_BYTES;
    if memo.key_bytes + cost > SCAN_MEMO_KEY_BYTES {
        *memo = ScanMemo::default();
    }
    if memo.scans.insert(text.into(), scan.clone()).is_none() {
        memo.key_bytes += cost;
    }
}

/// Whether `node` is, or sits inside, a `mod` item that carries a `#[cfg]`
/// no build satisfies (`#[cfg(any())]`). rustc strips the item before
/// loading any file for it or expanding a macro in it, so nothing there
/// declares an edge or leaves the scan incomplete (#15877).
fn module_disabled_in_every_build(node: &ra_ap_syntax::SyntaxNode) -> bool {
    node.ancestors()
        .filter_map(ast::Module::cast)
        .any(|enclosing| {
            enclosing
                .attrs()
                .any(|attr| attribute_disables_every_build(&attr.syntax().text().to_string()))
        })
}

fn scan_module_tree(text: &str) -> RustModuleTreeScan {
    #[cfg(test)]
    tests::UNCACHED_SCANS.with(|count| count.set(count.get() + 1));
    let Some(parse) = parse_clean_source_file(text) else {
        return RustModuleTreeScan::default();
    };
    let tree = parse.tree();
    let mut scan = RustModuleTreeScan {
        edges: Vec::new(),
        complete: true,
        items_complete: true,
        root_modules_complete: true,
        macro_module_roots: Vec::new(),
    };
    let mut nested_item_macro = false;
    for module in tree.syntax().descendants().filter_map(ast::Module::cast) {
        if module_disabled_in_every_build(module.syntax()) {
            continue;
        }
        let attributes = module
            .attrs()
            .map(|attr| attr.syntax().text().to_string())
            .collect::<Vec<_>>();
        let path_target = path_target_from_attributes(&attributes);
        if module.item_list().is_some() {
            if path_target != ModulePathTarget::Default {
                scan.complete = false;
                scan.items_complete = false;
            }
            continue;
        }
        let Some(name) = module.name() else {
            scan.complete = false;
            scan.items_complete = false;
            continue;
        };
        let Some(inline) = enclosing_inline_modules(&module) else {
            match (path_target, block_inline_modules(&module)) {
                (ModulePathTarget::Literal(path), Some(inline)) if !path.contains('\\') => {
                    scan.edges.push(RustModuleTreeEdge::BlockPath {
                        inline,
                        path: PathBuf::from(path),
                    });
                }
                _ => {
                    scan.complete = false;
                    scan.items_complete = false;
                }
            }
            continue;
        };
        match path_target {
            ModulePathTarget::Default => scan.edges.push(RustModuleTreeEdge::Default {
                inline,
                // `mod r#type;` resolves to `type.rs`.
                name: name.text().trim_start_matches("r#").to_string(),
            }),
            ModulePathTarget::Literal(path) if inline.is_empty() => {
                // A backslash separates components on Windows and is a plain
                // file-name character elsewhere, so which file the edge names
                // depends on the build host: the edge is kept, but the scan
                // can no longer prove a file unreached.
                if path.contains('\\') {
                    scan.complete = false;
                    scan.items_complete = false;
                }
                scan.edges
                    .push(RustModuleTreeEdge::Path(PathBuf::from(path)));
            }
            ModulePathTarget::Literal(path) => {
                // An item-level `#[path]` inside inline modules names a
                // file below the directory those modules own (#19984). A
                // backslash separates components only on Windows, so which
                // file it names depends on the build host: the scan can no
                // longer prove a file unreached then, as above.
                if path.contains('\\') {
                    scan.complete = false;
                    scan.items_complete = false;
                } else {
                    scan.edges.push(RustModuleTreeEdge::InlinePath {
                        inline,
                        path: PathBuf::from(path),
                    });
                }
            }
            ModulePathTarget::Unknown => {
                scan.complete = false;
                scan.items_complete = false;
                let (spelled, always_applies) = spelled_path_literals(&module);
                let candidates = if inline.is_empty() {
                    spelled
                } else {
                    Vec::new()
                };
                let offset: usize = module
                    .mod_token()
                    .map(|token| token.text_range().start().into())
                    .unwrap_or_else(|| module.syntax().text_range().start().into());
                let line = text
                    .get(..offset)
                    .map_or(1, |prefix| prefix.matches('\n').count() + 1);
                // A plain `#[path]`, or `cfg_attr` paths under `p` and
                // `not(p)`, always apply; otherwise a `cfg_attr` path may not,
                // leaving default resolution. A non-literal `#[path]` spells
                // nothing but still always applies.
                let default_applies = !always_applies
                    && !module.attrs().any(|attr| {
                        attr.path().is_some_and(|path| {
                            rust_ident_name(&path.syntax().text().to_string()) == "path"
                        })
                    });
                scan.edges.push(RustModuleTreeEdge::UnresolvedPath {
                    inline,
                    name: name.text().trim_start_matches("r#").to_string(),
                    line,
                    candidates,
                    default_applies,
                });
            }
        }
    }
    for macro_call in tree.syntax().descendants().filter_map(ast::MacroCall::cast) {
        if module_disabled_in_every_build(macro_call.syntax()) {
            continue;
        }
        let Some(path) = macro_call.path() else {
            continue;
        };
        let callee = path.syntax().text().to_string();
        let callee = callee.trim_start_matches("::");
        let callee = callee
            .strip_prefix("std::")
            .or_else(|| callee.strip_prefix("core::"))
            .or_else(|| callee.strip_prefix("alloc::"))
            .unwrap_or(callee);
        if !include_macro_callee_is_include(&path) {
            // A macro from any crate can expand to `mod x;` without
            // spelling `mod` here, so its expansion is unknown. Std macros
            // that cannot declare modules are the only exception.
            let item_position = macro_call.syntax().parent().is_some_and(|parent| {
                matches!(
                    parent.kind(),
                    SyntaxKind::SOURCE_FILE | SyntaxKind::ITEM_LIST
                )
            });
            let known_without_modules = if item_position {
                ITEM_MACROS_WITHOUT_MODULES.contains(&callee)
            } else {
                // Inside a body any other macro can expand to
                // `#[path = "x.rs"] mod x;`, directly as a statement or in
                // a block expression it returns.
                BODY_MACROS_WITHOUT_MODULES.contains(&callee)
            };
            // Arguments stay an unparsed token tree, so a call nested in
            // them (`println!("{}", dep::with_module!())`) is checked here.
            if !known_without_modules
                || macro_call
                    .token_tree()
                    .is_some_and(|tokens| nests_unknown_macro_call(&tokens))
            {
                scan.complete = false;
                if item_position {
                    if macro_call
                        .syntax()
                        .parent()
                        .is_some_and(|parent| parent.kind() == SyntaxKind::ITEM_LIST)
                    {
                        nested_item_macro = true;
                        let root = macro_call
                            .syntax()
                            .ancestors()
                            .filter_map(ast::Module::cast)
                            .last()
                            .and_then(|module| module.name())
                            .map(|name| {
                                crate::analysis::syntax::unraw_identifier(name.text()).to_string()
                            });
                        match root {
                            Some(root) if !scan.macro_module_roots.contains(&root) => {
                                scan.macro_module_roots.push(root);
                            }
                            Some(_) => {}
                            // No named module around it: read it as a
                            // top-level macro, which may add any name.
                            None => scan.items_complete = false,
                        }
                    } else {
                        scan.items_complete = false;
                    }
                }
            }
            continue;
        }
        match include_literal_path_from_macro_call(&macro_call) {
            Some(target) => scan.edges.push(RustModuleTreeEdge::Include(target)),
            // Includes build output (`OUT_DIR`) or a computed path. Generated
            // code can declare `#[path]` modules, so either is unknown.
            None => {
                scan.complete = false;
                scan.items_complete = false;
            }
        }
    }
    // Declarations and includes inside a token tree only exist after macro
    // expansion (`cfg_if! { ... include!("unix.rs"); }`).
    if tree.syntax().descendants_with_tokens().any(|element| {
        let in_token_tree = element
            .parent()
            .is_some_and(|parent| parent.kind() == SyntaxKind::TOKEN_TREE);
        in_token_tree
            && (element.kind() == SyntaxKind::MOD_KW
                || element.as_token().is_some_and(|token| {
                    token.kind() == SyntaxKind::IDENT && token.text() == "include"
                }))
    }) {
        scan.complete = false;
        scan.items_complete = false;
    }
    scan.root_modules_complete = scan.items_complete;
    if nested_item_macro {
        scan.items_complete = false;
    }
    scan
}

/// Whether a macro argument token tree spells a call (`name!(`, `name![`,
/// `name!{`) to a macro outside [`BODY_MACROS_WITHOUT_MODULES`].
fn nests_unknown_macro_call(tokens: &ast::TokenTree) -> bool {
    let tokens = tokens
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .collect::<Vec<_>>();
    tokens.windows(3).any(|window| {
        window[0].kind() == SyntaxKind::IDENT
            && window[1].kind() == SyntaxKind::BANG
            && matches!(
                window[2].kind(),
                SyntaxKind::L_PAREN | SyntaxKind::L_BRACK | SyntaxKind::L_CURLY
            )
            && !BODY_MACROS_WITHOUT_MODULES.contains(&window[0].text())
    })
}

/// Every `path = "<literal>"` a declaration's attributes introduce: a plain
/// `#[path = ..]`, and the attributes a `cfg_attr` introduces after its
/// predicate, nested `cfg_attr` included. A predicate's own `key = "value"`
/// pairs are skipped, even one whose key is `path`.
///
/// The second value is true when some introduced path always applies: a
/// plain `#[path]`, or two top-level `cfg_attr` paths whose predicates are
/// `p` and `not(p)`. Default resolution is then never the module's file.
fn spelled_path_literals(module: &ast::Module) -> (Vec<PathBuf>, bool) {
    let mut candidates = Vec::new();
    let mut plain_path = false;
    let mut predicates = Vec::new();
    for attr in module.attrs() {
        let tokens = attr
            .syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| !token.kind().is_trivia())
            .map(|token| (token.kind(), token.text().to_string()))
            .collect::<Vec<_>>();
        // `#[ .. ]` or `#![ .. ]`: the attribute body sits inside the brackets.
        let Some(open) = tokens
            .iter()
            .position(|(kind, _)| *kind == SyntaxKind::L_BRACK)
        else {
            continue;
        };
        let body = tokens
            .get(open + 1..tokens.len().saturating_sub(1))
            .unwrap_or_default();
        if !introduced_path_literals(body, &mut candidates) {
            continue;
        }
        match cfg_attr_arguments(body) {
            None => plain_path = true,
            // Only a predicate that alone gates a path directly can pair
            // with its negation; a nested `cfg_attr` adds a condition.
            Some(arguments) => {
                let direct = arguments.iter().skip(1).any(|argument| {
                    cfg_attr_arguments(argument).is_none()
                        && introduced_path_literals(argument, &mut Vec::new())
                });
                if let Some(predicate) = arguments.first().filter(|_| direct) {
                    predicates.push(
                        predicate
                            .iter()
                            .map(|(_, text)| text.as_str())
                            .collect::<String>(),
                    );
                }
            }
        }
    }
    let complementary = predicates
        .iter()
        .any(|predicate| predicates.contains(&format!("not({predicate})")));
    (candidates, plain_path || complementary)
}

/// The top-level comma-separated arguments of `cfg_attr(..)`, predicate
/// first, or `None` when `body` is not a `cfg_attr`.
fn cfg_attr_arguments(body: &[(SyntaxKind, String)]) -> Option<Vec<&[(SyntaxKind, String)]>> {
    // The parser tokenizes `cfg_attr` as a contextual keyword.
    let [
        (name_kind, name),
        (SyntaxKind::L_PAREN, _),
        inner @ ..,
        (SyntaxKind::R_PAREN, _),
    ] = body
    else {
        return None;
    };
    if name != "cfg_attr" || !matches!(name_kind, SyntaxKind::IDENT | SyntaxKind::CFG_ATTR_KW) {
        return None;
    }
    let mut depth = 0usize;
    let mut segment_start = 0usize;
    let mut arguments = Vec::new();
    for (position, (kind, _)) in inner.iter().enumerate() {
        match kind {
            SyntaxKind::L_PAREN | SyntaxKind::L_BRACK | SyntaxKind::L_CURLY => depth += 1,
            SyntaxKind::R_PAREN | SyntaxKind::R_BRACK | SyntaxKind::R_CURLY => {
                depth = depth.saturating_sub(1);
            }
            SyntaxKind::COMMA if depth == 0 => {
                arguments.push(inner.get(segment_start..position).unwrap_or_default());
                segment_start = position + 1;
            }
            _ => {}
        }
    }
    arguments.push(inner.get(segment_start..).unwrap_or_default());
    Some(arguments)
}

/// Collects the `path` literal of one attribute body (`path = ".."`, or
/// what `cfg_attr(<predicate>, <attr>, ..)` introduces, recursively), and
/// says whether it introduced any.
fn introduced_path_literals(body: &[(SyntaxKind, String)], candidates: &mut Vec<PathBuf>) -> bool {
    if let [
        (SyntaxKind::IDENT, key),
        (SyntaxKind::EQ, _),
        (SyntaxKind::STRING, value),
    ] = body
        && rust_ident_name(key) == "path"
        && let Some(literal) = parse_rust_string_literal(value)
    {
        if !candidates.contains(&PathBuf::from(&literal)) {
            candidates.push(PathBuf::from(literal));
        }
        return true;
    }
    // The lexer may also emit `r` `#` `path` as three tokens.
    if let [
        (SyntaxKind::IDENT, raw),
        (SyntaxKind::POUND, _),
        (SyntaxKind::IDENT, key),
        (SyntaxKind::EQ, _),
        (SyntaxKind::STRING, value),
    ] = body
        && raw == "r"
        && rust_ident_name(key) == "path"
        && let Some(literal) = parse_rust_string_literal(value)
    {
        if !candidates.contains(&PathBuf::from(&literal)) {
            candidates.push(PathBuf::from(literal));
        }
        return true;
    }
    let Some(arguments) = cfg_attr_arguments(body) else {
        return false;
    };
    // The predicate introduces nothing; every argument after it is visited.
    let mut introduced = false;
    for argument in arguments.into_iter().skip(1) {
        introduced |= introduced_path_literals(argument, candidates);
    }
    introduced
}

/// The inline modules enclosing an out-of-line declaration, outermost first,
/// or `None` when the declaration sits outside the item tree (a function body
/// or other block).
pub(crate) fn enclosing_inline_modules(module: &ast::Module) -> Option<Vec<String>> {
    let mut names = Vec::new();
    for ancestor in module.syntax().ancestors().skip(1) {
        match ancestor.kind() {
            SyntaxKind::SOURCE_FILE => {
                names.reverse();
                return Some(names);
            }
            SyntaxKind::ITEM_LIST => {}
            SyntaxKind::MODULE => {
                let inline = ast::Module::cast(ancestor)?;
                names.push(inline.name()?.text().trim_start_matches("r#").to_string());
            }
            _ => return None,
        }
    }
    None
}

/// The inline modules enclosing a `mod` declaration that sits in a block (a
/// function body, a `const` initializer), outermost first; empty when no
/// inline module encloses the block. rustc resolves the declaration's
/// `#[path]` below the directory those modules own (`mod m { fn f() {
/// #[path = "x.rs"] mod x; } }` in a crate root loads `m/x.rs`).
///
/// `None` when an enclosing inline module is unnamed or carries an outer
/// `#[path]` of its own, in any spelling: that attribute moves the directory,
/// so this reading cannot place the target. The inner form
/// (`mod m { #![path = "dir"] .. }`) is not read: the block is then placed
/// below `m/`, where rustc loads nothing.
pub(crate) fn block_inline_modules(module: &ast::Module) -> Option<Vec<String>> {
    let mut names = Vec::new();
    for ancestor in module.syntax().ancestors().skip(1) {
        if ancestor.kind() != SyntaxKind::MODULE {
            continue;
        }
        let inline = ast::Module::cast(ancestor)?;
        let attributes = inline
            .attrs()
            .map(|attr| attr.syntax().text().to_string())
            .collect::<Vec<_>>();
        if path_target_from_attributes(&attributes) != ModulePathTarget::Default {
            return None;
        }
        names.push(inline.name()?.text().trim_start_matches("r#").to_string());
    }
    names.reverse();
    Some(names)
}

#[cfg(test)]
mod tests;
