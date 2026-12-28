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
//! the other way round: the unwrapped pin is withheld whenever the owner's
//! module, or a module around it in the same file, holds a macro call in
//! item position that is not a standard macro known to write no type.
//!
//! A macro call inside a function body or an `impl` writes no item of the
//! owner's module. One in a sibling or nested module (`mod tests`) reaches
//! the owner only through an import, which `file_rebinds_prelude_name`
//! reads.
//!
//! Not read: an attribute or derive macro, and a macro call in another file
//! whose items the owner's file imports (`use super::*;`).

use super::super::super::super::rust_index::RustIndex;
use super::super::super::call_identity::MacroDefinitions;
use super::super::super::reveal::flattened_use_paths;
use ra_ap_syntax::ast::HasName;
use ra_ap_syntax::{AstNode, Edition, SyntaxKind, SyntaxNode, ast};
use std::path::Path;

/// Standard macros that expand to an expression or to nothing, so a call of
/// one writes no item. With `thread_local!`, which declares statics only,
/// these are the calls that keep the reading, each only while nothing in
/// the workspace may define or rename a macro of its name.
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

/// Whether a macro call in the module of the owner `name`, declared at
/// `owner_start_line` of `source` (the file at `file`), or in a module
/// around it in that file, may declare or import a standard type name.
pub(super) fn module_macro_may_bind(
    file: &Path,
    source: &str,
    owner_start_line: usize,
    name: &str,
    index: &RustIndex,
) -> bool {
    index.call_identity_memos.memo_flag(
        format!(
            "macro-made-name {name} {owner_start_line} {}",
            file.display()
        ),
        || may_bind(source, owner_start_line, name, index),
    )
}

fn may_bind(source: &str, owner_start_line: usize, name: &str, index: &RustIndex) -> bool {
    if !source.contains('!') {
        return false;
    }
    let uses = flattened_use_paths(source);
    let mut editions = EDITIONS.to_vec();
    editions.dedup();
    editions.into_iter().any(|edition| {
        let parsed = ast::SourceFile::parse(source, edition);
        let root = parsed.syntax_node();
        // The item lists the owner sits in. An owner this cannot place is
        // read against every module of the file.
        let around: Option<Vec<SyntaxNode>> = owner_node(&root, source, owner_start_line, name)
            .map(|owner| {
                owner
                    .ancestors()
                    .filter(|node| {
                        matches!(node.kind(), SyntaxKind::SOURCE_FILE | SyntaxKind::ITEM_LIST)
                    })
                    .collect()
            });
        root.descendants()
            .filter_map(ast::MacroCall::cast)
            .filter(|call| {
                call.syntax().parent().is_some_and(|parent| {
                    matches!(
                        parent.kind(),
                        SyntaxKind::SOURCE_FILE | SyntaxKind::ITEM_LIST
                    ) && around
                        .as_ref()
                        .is_none_or(|around| around.contains(&parent))
                })
            })
            .any(|call| !writes_no_type(&call, &uses, index))
    })
}

/// The `fn name` item that starts on 1-based `line`.
fn owner_node(root: &SyntaxNode, source: &str, line: usize, name: &str) -> Option<SyntaxNode> {
    let line_start: usize = source
        .split_inclusive('\n')
        .take(line.checked_sub(1)?)
        .map(str::len)
        .sum();
    let line_end = line_start + source[line_start..].split_inclusive('\n').next()?.len();
    let mut found = root.descendants().filter_map(ast::Fn::cast).filter(|item| {
        item.name().is_some_and(|item_name| {
            let at: usize = item_name.syntax().text_range().start().into();
            item_name.text().trim_start_matches("r#") == name.trim_start_matches("r#")
                && (line_start..line_end).contains(&at)
        })
    });
    let owner = found.next()?;
    found.next().is_none().then(|| owner.syntax().clone())
}

/// Whether `call` is a standard macro that writes no type: a listed name,
/// bare or under `std` / `core`, that nothing in the workspace or the
/// file's imports can have put another macro under.
fn writes_no_type(
    call: &ast::MacroCall,
    uses: &[super::super::super::reveal::UsePath],
    index: &RustIndex,
) -> bool {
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
    let qualifier = path
        .qualifier()
        .map(|qualifier| qualifier.syntax().text().to_string().replace(' ', ""));
    let workspace = workspace_macro_names(index);
    (EXPRESSION_MACROS.contains(&name.as_str()) || name == "thread_local")
        && qualifier
            .as_deref()
            .is_none_or(|text| matches!(text, "std" | "::std" | "core" | "::core"))
        && !workspace.defines_macros
        && !workspace.defined.contains(&name)
        && !workspace.aliases.contains(&name)
        && !uses.iter().any(|import| {
            let last = import.path.rsplit("::").next().unwrap_or("");
            let first = import
                .path
                .trim_start_matches("::")
                .split("::")
                .next()
                .unwrap_or("");
            // A glob may bring a macro of the name in; a plain import of it
            // counts unless it names the standard one.
            (last == "*" && !matches!(first, "std" | "core"))
                || (import.alias.is_none() && last == name && !matches!(first, "std" | "core"))
        })
}

/// The macro names the workspace defines or renames, read once per index.
fn workspace_macro_names(index: &RustIndex) -> &MacroDefinitions {
    index.call_identity_memos.macro_definitions(|| {
        let mut found = MacroDefinitions::default();
        for facts in index.files().values() {
            let source = &facts.source;
            if source.contains("as") {
                for import in flattened_use_paths(source) {
                    if let Some(alias) = import.alias {
                        found.aliases.insert(alias);
                    }
                }
            }
            if !source.contains("macro_rules") {
                continue;
            }
            for edition in EDITIONS {
                let parsed = ast::SourceFile::parse(source, edition);
                let root = parsed.syntax_node();
                let mut listed = 0usize;
                for rule in root.descendants().filter_map(ast::MacroRules::cast) {
                    listed += 1;
                    match rule.name() {
                        Some(name) => {
                            found.defined.insert(name.text().to_string());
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
