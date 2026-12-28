//! A macro that may give `Option` or `Result` another meaning (#21901).
//!
//! [`super::wrapper`] takes the owner's declared `Option<..>` / `Result<..>`
//! for the standard type once no workspace item declares the name and the
//! owner's file imports nothing else under it. A macro call can do either
//! without spelling it where those scans look:
//!
//! ```text
//! macro_rules! mk { ($n:ident) => { pub struct $n<T>(pub T); /* .. */ }; }
//! mk!(Option);
//! ```
//!
//! What a macro call writes is not read. Four attempts to read it (follow
//! the call to its definitions; ask where the name's token can come from)
//! each left routes open: a wrapper, a rename, a macro handed over by name,
//! a generated macro, a keyword or a path handed over as a fragment, a
//! repetition, a glob import, an included file. So the reading is closed
//! the other way round: the unwrapped pin is withheld whenever a scope the
//! owner sits in (the file, an inline module, a block) holds a macro call
//! that is not a standard macro known to write no type.
//!
//! A macro call inside another function's body or an `impl` writes no item
//! of the owner's scopes. One in a sibling or nested module (`mod tests`)
//! reaches the owner only through an import: `file_rebinds_prelude_name`
//! reads globs and plainly spelled imports, and [`imports`] reads the
//! file's imports again on the syntax tree for the spellings it misses.
//!
//! Not read: an attribute or derive macro, and a macro call in another file
//! whose items the owner's file imports (`use super::*;`).

use super::super::super::super::rust_index::RustIndex;
use super::super::super::call_identity::MacroDefinitions;
use crate::analysis::syntax::rust_nesting_refusal;
use ra_ap_syntax::ast::HasName;
use ra_ap_syntax::{AstNode, Edition, SyntaxKind, SyntaxNode, ast};
use std::path::Path;

/// Standard macros that expand to an expression or to nothing, so a call of
/// one writes no item. With `thread_local!`, which declares statics only,
/// these are the calls that keep the reading, each only when written bare
/// and while nothing in the workspace may define or rename a macro of its name.
const EXPRESSION_MACROS: [&str; 31] = [
    "assert",
    "assert_eq",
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
    "line",
    "matches",
    "module_path",
    "option_env",
    "panic",
    "print",
    "println",
    "stringify",
    "todo",
    "unimplemented",
    "unreachable",
    "vec",
    "write",
    "writeln",
];

/// Every edition a file is read under: a macro may carry a name a later
/// edition reserves (`try`, `gen`), and its call is no macro call there.
const EDITIONS: [Edition; 4] = [
    Edition::Edition2015,
    Edition::Edition2018,
    Edition::Edition2021,
    Edition::CURRENT,
];

/// Whether a macro call in a scope of the owner `name`, declared at
/// `owner_start_line` of `source` (the file at `file`), may declare or
/// import `std_type`, or an import of the file binds that name in a
/// spelling the text scans do not read (`use g::r#Option;`, `use{g::Option};`).
pub(super) fn module_macro_may_bind(
    file: &Path,
    source: &str,
    owner_start_line: usize,
    name: &str,
    std_type: &str,
    index: &RustIndex,
) -> bool {
    index.call_identity_memos.memo_flag(
        format!(
            "macro-made-name {std_type} {name} {owner_start_line} {}",
            file.display()
        ),
        || may_bind(source, owner_start_line, name, std_type, index),
    )
}

fn may_bind(
    source: &str,
    owner_start_line: usize,
    name: &str,
    std_type: &str,
    index: &RustIndex,
) -> bool {
    if !source.contains('!') && !source.contains(std_type) {
        return false;
    }
    // A source over the nesting budget is not parsed (the parser and the
    // tree drop recurse per level); what its macro calls are is not known.
    if rust_nesting_refusal(source).is_some() {
        return true;
    }
    let mut editions = EDITIONS.to_vec();
    editions.dedup();
    let mut readings: Vec<(SyntaxNode, Option<SyntaxNode>)> = editions
        .into_iter()
        .map(|edition| {
            let root = ast::SourceFile::parse(source, edition).syntax_node();
            let owner = owner_node(&root, source, owner_start_line, name);
            (root, owner)
        })
        .collect();
    // An edition that cannot read the owner's own header (`fn gen` under
    // 2024) is not the file's edition, unless none reads it.
    if readings.iter().any(|(_, owner)| owner.is_some()) {
        readings.retain(|(_, owner)| owner.is_some());
    }
    readings.into_iter().any(|(root, owner)| {
        let imports = imports(&root);
        let std_module = if std_type == "Result" {
            "result"
        } else {
            "option"
        };
        if imports.iter().any(|import| {
            import.bound == std_type
                && !["std", "core"]
                    .iter()
                    .any(|root| import.path == format!("{root}::{std_module}::{std_type}"))
        }) {
            return true;
        }
        if !source.contains('!') {
            return false;
        }
        // The scopes the owner sits in: the file, inline modules, and any
        // block around it. An owner this cannot place is read against every
        // scope of the file.
        let around: Option<Vec<SyntaxNode>> = owner.map(|owner| {
            owner
                .ancestors()
                .filter(|node| is_scope(node.kind()))
                .collect()
        });
        root.descendants()
            .filter_map(ast::MacroCall::cast)
            .filter(|call| {
                // A call in item or statement position lands its items in
                // the scope right around it. One in an `impl`, an `extern`
                // block, a type or an expression declares nothing there.
                call.syntax()
                    .ancestors()
                    .skip(1)
                    .find(|node| {
                        !matches!(node.kind(), SyntaxKind::MACRO_EXPR | SyntaxKind::EXPR_STMT)
                    })
                    .is_some_and(|scope| {
                        is_scope(scope.kind())
                            && around.as_ref().is_none_or(|around| around.contains(&scope))
                    })
            })
            .any(|call| !writes_no_type(&call, &imports, index))
    })
}

fn is_scope(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        SyntaxKind::SOURCE_FILE | SyntaxKind::ITEM_LIST | SyntaxKind::STMT_LIST
    )
}

fn raw(text: &str) -> &str {
    text.trim_start_matches("r#")
}

/// One name a `use` of the file binds: the name (its rename, or the last
/// segment) and the full path, both without `r#`, spaces or a leading `::`.
struct Import {
    bound: String,
    path: String,
}

/// Every name the file's `use` declarations bind, read from the syntax tree
/// so the spelling (`use{a::B};`, `r#B`, comments) does not matter. Globs
/// are left to `file_rebinds_prelude_name`.
fn imports(root: &SyntaxNode) -> Vec<Import> {
    let mut out = Vec::new();
    for tree in root.descendants().filter_map(ast::UseTree::cast) {
        if tree.use_tree_list().is_some() || tree.star_token().is_some() {
            continue;
        }
        // The path of this leaf, prefixed by every enclosing `a::{..}`.
        let mut segments: Vec<String> = Vec::new();
        let mut trees = vec![tree.clone()];
        trees.extend(
            tree.syntax()
                .ancestors()
                .skip(1)
                .filter_map(ast::UseTree::cast),
        );
        for part in trees.iter().rev() {
            if let Some(path) = part.path() {
                segments.extend(
                    path.syntax()
                        .descendants()
                        .filter_map(ast::NameRef::cast)
                        .map(|name| raw(name.text()).to_string()),
                );
            }
        }
        let renamed = tree
            .rename()
            .and_then(|rename| rename.name())
            .map(|name| raw(name.text()).to_string());
        // `use a::Name::{self};` binds `Name`.
        if segments.last().is_some_and(|last| last == "self") && segments.len() > 1 {
            segments.pop();
        }
        let Some(bound) = renamed.or_else(|| segments.last().cloned()) else {
            continue;
        };
        out.push(Import {
            bound,
            path: segments.join("::"),
        });
    }
    out
}

/// The `fn name` item whose header (from its first token to its name)
/// covers 1-based `line`.
fn owner_node(root: &SyntaxNode, source: &str, line: usize, name: &str) -> Option<SyntaxNode> {
    let line_start: usize = source
        .split_inclusive('\n')
        .take(line.checked_sub(1)?)
        .map(str::len)
        .sum();
    let line_end = line_start + source[line_start..].split_inclusive('\n').next()?.len();
    let mut found = root.descendants().filter_map(ast::Fn::cast).filter(|item| {
        item.name().is_some_and(|item_name| {
            let name_at: usize = item_name.syntax().text_range().start().into();
            let starts: usize = item.syntax().text_range().start().into();
            raw(item_name.text()) == raw(name) && starts < line_end && name_at >= line_start
        })
    });
    let owner = found.next()?;
    found.next().is_none().then(|| owner.syntax().clone())
}

/// Whether `call` is a standard macro that writes no type: a listed name,
/// written bare, that no workspace `macro_rules!`, no included file, no
/// `#[macro_use] extern crate` and no import of the file can have put
/// another macro under. A qualified call (`core::vec!`) is not taken for
/// the standard one: a dependency can be renamed to `core` in the manifest.
fn writes_no_type(call: &ast::MacroCall, imports: &[Import], index: &RustIndex) -> bool {
    let Some(path) = call.path() else {
        return false;
    };
    let Some(name) = path
        .segment()
        .and_then(|segment| segment.name_ref())
        .map(|name| name.text().to_string())
    else {
        return false;
    };
    let workspace = workspace_macro_names(index);
    (EXPRESSION_MACROS.contains(&name.as_str()) || name == "thread_local")
        && path.syntax().text().to_string().trim() == name
        && !workspace.defines_macros
        && !workspace.macro_use_crate
        && !workspace.defined.contains(&name)
        // Any import of the name counts, whatever root it names. A glob
        // that could bring a macro in already refuses the file
        // (`file_rebinds_prelude_name`).
        && !imports.iter().any(|import| import.bound == name)
}

/// The macro names the workspace defines, read once per index.
fn workspace_macro_names(index: &RustIndex) -> &MacroDefinitions {
    index.call_identity_memos.macro_definitions(|| {
        let mut found = MacroDefinitions::default();
        for facts in index.files().values() {
            let source = &facts.source;
            let brings_macros = source.contains("macro_use") && source.contains("extern");
            let includes = source.contains("include");
            if !source.contains("macro_rules") && !brings_macros && !includes {
                continue;
            }
            // A file over the nesting budget is not parsed: it may define
            // or bring in a macro of any name.
            if rust_nesting_refusal(source).is_some() {
                found.defines_macros = true;
                continue;
            }
            for edition in EDITIONS {
                let parsed = ast::SourceFile::parse(source, edition);
                let root = parsed.syntax_node();
                // `#[macro_use] extern crate dep;` puts every macro `dep`
                // exports, under whatever name, in scope of the whole crate.
                found.macro_use_crate |= brings_macros
                    && root
                        .descendants()
                        .filter_map(ast::ExternCrate::cast)
                        .any(|item| {
                            item.syntax().text().to_string().contains("macro_use")
                                && !item.name_ref().is_some_and(|name| {
                                    matches!(raw(name.text()), "std" | "core" | "alloc")
                                })
                        });
                // An included file is not indexed: it may define a macro of
                // any name, and textual scope carries it into later files.
                // The word alone counts, so a renamed import of the macro
                // (`use core::include as pull;`) or a call written inside
                // another macro's arguments is not missed.
                found.defines_macros |= includes
                    && root
                        .descendants_with_tokens()
                        .filter_map(|element| element.into_token())
                        .any(|token| raw(token.text()) == "include");
                let mut listed = 0usize;
                for rule in root.descendants().filter_map(ast::MacroRules::cast) {
                    listed += 1;
                    match rule.name() {
                        Some(name) => {
                            found.defined.insert(raw(name.text()).to_string());
                        }
                        None => found.defines_macros = true,
                    }
                }
                // A definition written by another macro, or inside another
                // macro's arguments, is tokens: it is not listed above.
                let spelled = root
                    .descendants_with_tokens()
                    .filter_map(|element| element.into_token())
                    .filter(|token| token.text() == "macro_rules")
                    .count();
                found.defines_macros |= spelled > listed;
            }
        }
        found
    })
}
