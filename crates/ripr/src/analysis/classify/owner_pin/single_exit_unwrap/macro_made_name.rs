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
//! Where the name is spelled does not settle it: the call may reach `mk!`
//! through a wrapper, a rename, a macro handed over by name, a generated
//! macro or an included file. So each module-level macro call of the owner's
//! file is judged by what its definitions can write, and the unwrapped pin
//! is withheld unless every such call is shown to write no item of the name:
//!
//! - A call of workspace `macro_rules!` definitions (every definition of the
//!   called name, or of the name a `use` of the file renames) keeps the pin
//!   when each definition holds no `use` or `extern crate`, declares nothing
//!   from a metavariable (`struct $n`) if the call hands over the name or an
//!   item keyword, and calls only the listed standard macros that expand to
//!   an expression or workspace macros that pass the same reading.
//! - A call of a macro the index does not hold keeps the pin unless it is
//!   `include!`, is handed the name or an item keyword, the workspace has a
//!   macro that defines macros, or the macro may come from a workspace
//!   package the run did not index: its path starts at a member crate (or a
//!   rename of one), some `use` takes its name from one, or it is called
//!   bare with nothing binding it while a glob import of the file or a
//!   `#[macro_use] extern crate` reaches one.
//! - Arguments that hold another macro call withhold either way.
//!
//! A literal `struct Option` inside a definition is already counted by the
//! workspace type-name table. A macro call inside a function body or an
//! `impl` writes no item of the owner's module and is not read.
//!
//! Not read: a macro of a crate outside the workspace that declares the
//! name without being handed it, an attribute or derive macro, and a macro
//! call in the file of a parent module reached by `use super::*;`.

use super::super::super::super::rust_index::RustIndex;
use super::super::super::call_identity::{MacroDefinition, MacroDefinitions};
use super::super::super::reveal::flattened_use_paths;
use ra_ap_syntax::ast::HasName;
use ra_ap_syntax::{AstNode, SyntaxKind, SyntaxNode, T, ast};

/// Standard macros that expand to an expression or to nothing, so a call of
/// one writes no item. Each counts only while the workspace defines no
/// `macro_rules!` of its name.
const EXPRESSION_MACROS: [&str; 30] = [
    "assert",
    "assert_eq",
    "assert_ne",
    "cfg",
    "column",
    "compile_error",
    "concat",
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

/// The standard names [`super::wrapper`] reads, in [`MacroDefinition::hands`]
/// order.
const NAMES: [&str; 2] = ["Option", "Result"];

/// How many workspace macros one call is followed through.
const MAX_DEPTH: usize = 12;

/// Whether a module-level macro call of `source` (the owner's file at
/// `file`) may declare or import `std_type` in a module of that file.
pub(super) fn module_macro_may_bind(
    file: &std::path::Path,
    source: &str,
    std_type: &str,
    index: &RustIndex,
) -> bool {
    // One answer per file and name: the assertion that asks is one of many.
    index.call_identity_memos.memo_flag(
        format!("macro-made-name {std_type} {}", file.display()),
        || may_bind(source, std_type, index),
    )
}

fn may_bind(source: &str, std_type: &str, index: &RustIndex) -> bool {
    if !source.contains('!') {
        return false;
    }
    let Some(slot) = NAMES.iter().position(|name| *name == std_type) else {
        return true;
    };
    let parsed = ast::SourceFile::parse(source, ra_ap_syntax::Edition::CURRENT);
    let calls: Vec<ast::MacroCall> = parsed
        .syntax_node()
        .descendants()
        .filter_map(ast::MacroCall::cast)
        .filter(|call| {
            call.syntax().parent().is_some_and(|parent| {
                matches!(
                    parent.kind(),
                    SyntaxKind::SOURCE_FILE | SyntaxKind::ITEM_LIST
                )
            })
        })
        .collect();
    if calls.is_empty() {
        return false;
    }
    let definitions = workspace_definitions(index);
    let uses = flattened_use_paths(source);
    calls.iter().any(|call| {
        let Some(path) = call.path() else {
            return true;
        };
        let Some(name) = path
            .segment()
            .and_then(|segment| segment.name_ref())
            .map(|name| name.text().trim_start_matches("r#").to_string())
        else {
            return true;
        };
        // Identifiers compare after normalization, which is not done here.
        if !name.is_ascii() {
            return true;
        }
        let arguments = call
            .token_tree()
            .map(|tree| tokens(tree.syntax()))
            .unwrap_or_default();
        let (unnamed, nested) = called_macros(&arguments);
        let handed = spells(&arguments, std_type);
        if unnamed
            || nested
                .iter()
                .any(|inner| may_write(inner, true, definitions, slot, &mut Vec::new()))
        {
            return true;
        }
        // The called name, and any name a `use` binds it from.
        let mut called = vec![name.clone()];
        for import in &uses {
            let last = import.path.rsplit("::").next().unwrap_or("");
            if import.alias.as_deref().unwrap_or(last) == name {
                called.push(last.trim_start_matches("r#").to_string());
            }
        }
        called.extend(
            definitions
                .renamed
                .get(&name)
                .into_iter()
                .flatten()
                .cloned(),
        );
        if !called
            .iter()
            .any(|called| definitions.by_name.contains_key(called))
        {
            // A macro the index does not hold.
            let qualifier = path
                .qualifier()
                .map(|qualifier| qualifier.syntax().text().to_string().replace(' ', ""));
            let standard = qualifier
                .as_deref()
                .is_none_or(|text| matches!(text, "std" | "::std" | "core" | "::core"));
            // One of a workspace package the run did not index: its
            // definition is not shown, so what it writes is not known.
            let unseen_member = match &qualifier {
                Some(text) => {
                    definitions.members.contains(first_segment(text))
                        || definitions.from_members.contains(&name)
                }
                None => {
                    called
                        .iter()
                        .any(|called| definitions.from_members.contains(called))
                        || (called.len() == 1
                            && name != "thread_local"
                            && !EXPRESSION_MACROS.contains(&name.as_str())
                            && (definitions.macro_use_member
                                || uses.iter().any(|import| {
                                    import.path.ends_with("::*")
                                        && definitions.members.contains(first_segment(&import.path))
                                })))
                }
            };
            return unseen_member
                || definitions.defines_macros
                || name == "include"
                || (handed && !(standard && name == "thread_local"));
        }
        called
            .iter()
            .filter(|called| definitions.by_name.contains_key(*called))
            .any(|called| may_write(called, handed, definitions, slot, &mut Vec::new()))
    })
}

/// The first segment of a path, without a leading `::` or `r#`.
fn first_segment(path: &str) -> &str {
    path.trim_start_matches("::")
        .split("::")
        .next()
        .unwrap_or("")
        .trim_start_matches("r#")
}

/// Whether tokens spell an item keyword or `std_type`.
fn spells(tokens: &[(SyntaxKind, String)], std_type: &str) -> bool {
    tokens.iter().any(|(kind, text)| {
        matches!(
            kind,
            T![struct] | T![enum] | T![type] | T![use] | T![extern] | T![mod]
        ) || (*kind == SyntaxKind::IDENT
            && [std_type, "union"].contains(&text.trim_start_matches("r#")))
    })
}

/// Whether a call of `name` may write an item of the standard name at
/// `slot`, given whether its arguments may hold that name or an item
/// keyword. A listed expression macro writes none; a workspace macro is
/// followed through every definition of its name and the macros those call.
fn may_write(
    name: &str,
    handed: bool,
    definitions: &MacroDefinitions,
    slot: usize,
    open: &mut Vec<String>,
) -> bool {
    let Some(known) = definitions.by_name.get(name) else {
        return !EXPRESSION_MACROS.contains(&name);
    };
    // A macro already being followed is judged where it was first met.
    if open.iter().any(|seen| seen == name) {
        return false;
    }
    if open.len() >= MAX_DEPTH {
        return true;
    }
    open.push(name.to_string());
    let writes = known.iter().any(|definition| {
        definition.writes_import
            || (handed && definition.declares)
            || definition.calls.iter().any(|inner| {
                may_write(
                    inner,
                    handed || definition.hands[slot],
                    definitions,
                    slot,
                    open,
                )
            })
    });
    open.pop();
    writes
}

fn workspace_definitions(index: &RustIndex) -> &MacroDefinitions {
    index.call_identity_memos.macro_definitions(|| {
        let mut found = MacroDefinitions {
            members: index.workspace_member_crates().clone(),
            ..MacroDefinitions::default()
        };
        // Renames of a member crate first: the imports below are read
        // against them.
        let mut imports = Vec::new();
        for facts in index.files().values() {
            if facts.source.contains("extern") {
                let parsed = ast::SourceFile::parse(&facts.source, ra_ap_syntax::Edition::CURRENT);
                for item in parsed
                    .syntax_node()
                    .descendants()
                    .filter_map(ast::ExternCrate::cast)
                {
                    let Some(krate) = item
                        .name_ref()
                        .map(|name| name.text().trim_start_matches("r#").to_string())
                    else {
                        continue;
                    };
                    if !found.members.contains(&krate) {
                        continue;
                    }
                    found.macro_use_member |=
                        item.syntax().text().to_string().contains("macro_use");
                    if let Some(alias) = item.rename().and_then(|rename| rename.name()) {
                        found
                            .members
                            .insert(alias.text().trim_start_matches("r#").to_string());
                    }
                }
            }
            for import in flattened_use_paths(&facts.source) {
                if let Some(alias) = &import.alias
                    && !import.path.trim_start_matches("::").contains("::")
                    && found.members.contains(first_segment(&import.path))
                {
                    found
                        .members
                        .insert(alias.trim_start_matches("r#").to_string());
                }
                imports.push(import);
            }
        }
        for import in imports {
            let last = import
                .path
                .rsplit("::")
                .next()
                .unwrap_or("")
                .trim_start_matches("r#")
                .to_string();
            if found.members.contains(first_segment(&import.path)) {
                found.from_members.insert(last.clone());
                if let Some(alias) = &import.alias {
                    found
                        .from_members
                        .insert(alias.trim_start_matches("r#").to_string());
                }
            }
            if let Some(alias) = import.alias {
                found
                    .renamed
                    .entry(alias.trim_start_matches("r#").to_string())
                    .or_default()
                    .push(last);
            }
        }
        for facts in index.files().values() {
            if !facts.source.contains("macro_rules") {
                continue;
            }
            let parsed = ast::SourceFile::parse(&facts.source, ra_ap_syntax::Edition::CURRENT);
            let mut listed = 0usize;
            for rule in parsed
                .syntax_node()
                .descendants()
                .filter_map(ast::MacroRules::cast)
            {
                listed += 1;
                let body = rule
                    .token_tree()
                    .map(|tree| tokens(tree.syntax()))
                    .unwrap_or_default();
                let Some(name) = rule
                    .name()
                    .map(|name| name.text().trim_start_matches("r#").to_string())
                else {
                    found.defines_macros = true;
                    continue;
                };
                let (unnamed, calls) = called_macros(&body);
                found.defines_macros |= body
                    .iter()
                    .any(|(kind, text)| *kind == SyntaxKind::IDENT && text == "macro_rules");
                found
                    .by_name
                    .entry(name)
                    .or_default()
                    .push(MacroDefinition {
                        writes_import: unnamed
                            || body
                                .iter()
                                .any(|(kind, _)| matches!(kind, T![use] | T![extern])),
                        calls,
                        declares: body.windows(2).any(|pair| {
                            (matches!(pair[0].0, T![struct] | T![enum] | T![type])
                                || (pair[0].0 == SyntaxKind::IDENT && pair[0].1 == "union"))
                                && pair[1].0 == T![$]
                        }),
                        hands: NAMES.map(|std_type| spells(&body, std_type)),
                    });
            }
            // A definition spelled inside another macro's arguments is tokens,
            // not an item: it is not listed above.
            let spelled = tokens(&parsed.syntax_node())
                .iter()
                .filter(|(kind, text)| *kind == SyntaxKind::IDENT && text == "macro_rules")
                .count();
            found.defines_macros |= spelled > listed;
        }
        found
    })
}

/// The tokens of `node`, comments and whitespace left out.
fn tokens(node: &SyntaxNode) -> Vec<(SyntaxKind, String)> {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .map(|token| (token.kind(), token.text().to_string()))
        .collect()
}

/// The macros `tokens` call (`name!(`, `name![`, `name!{`): whether some
/// call's name cannot be read as one bare identifier (a path, a
/// metavariable, a group), and the names of the others.
fn called_macros(tokens: &[(SyntaxKind, String)]) -> (bool, Vec<String>) {
    let mut unnamed = false;
    let mut names = Vec::new();
    for at in 1..tokens.len() {
        let opens = tokens
            .get(at + 1)
            .is_some_and(|(next, _)| matches!(next, T!['('] | T!['['] | T!['{']));
        if tokens[at].0 != T![!] || !opens {
            continue;
        }
        let (kind, text) = &tokens[at - 1];
        match kind {
            SyntaxKind::IDENT => {
                // `::`, also as the two `:` tokens a token tree holds, or a
                // metavariable. One `:` (`field: vec![..]`) precedes a bare name.
                let before = |back: usize| at.checked_sub(back).map(|index| tokens[index].0);
                let qualified = match before(2) {
                    Some(T![::] | T![$]) => true,
                    Some(T![:]) => before(3) == Some(T![:]),
                    _ => false,
                };
                if qualified || !text.is_ascii() {
                    unnamed = true;
                } else {
                    names.push(text.trim_start_matches("r#").to_string());
                }
            }
            // `$m!(..)`, `$($m)!(..)` and the like.
            T![')'] | T![']'] | T!['}'] | T![$] => unnamed = true,
            // Anything else before `!(` is an operand's negation.
            _ => {}
        }
    }
    (unnamed, names)
}
