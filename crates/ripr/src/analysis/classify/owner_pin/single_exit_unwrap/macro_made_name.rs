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
//! Which macro a call reaches is not followed: a wrapper, a rename, a macro
//! handed over by name or a generated macro all defeat that. The reading
//! asks instead where the name's token can come from. An expansion is built
//! from the text of macro definitions and from call arguments, so the name
//! lands in a declaration only if one of those spells it where a
//! declaration could pick it up. The unwrapped pin is withheld when the
//! owner's file has a module-level macro call, other than a standard macro
//! that writes no type, and:
//!
//! - that call is `include!` (under any name) of a file the index does not
//!   hold, or
//! - its arguments spell the name outside a plain type position, or
//!   anywhere when the macro may be the workspace's and some workspace
//!   macro places a metavariable where a declaration takes its name
//!   (`struct $n`); or
//! - some workspace macro text spells the name outside a plain type
//!   position (see [`may_declare`]), or a file outside the index is
//!   included by a literal path.
//!
//! A macro call inside a function body or an `impl` writes no item of the
//! owner's module and is not read. A literal `struct Option` outside macro
//! text is counted by the workspace type-name table.
//!
//! Not read: a macro whose definition the run did not index (another crate,
//! a workspace package outside the indexed set, a file written at build
//! time) that declares the name without being handed it; an attribute or
//! derive macro; and a macro call in another file whose items the owner's
//! file imports (`use super::*;`).

use super::super::super::super::rust_index::RustIndex;
use super::super::super::call_identity::MacroDefinitions;
use super::super::super::reveal::flattened_use_paths;
use ra_ap_syntax::ast::HasName;
use ra_ap_syntax::{AstNode, SyntaxKind, SyntaxNode, T, ast};
use std::path::{Component, Path, PathBuf};

/// Standard macros that expand to an expression or to nothing, so a call of
/// one writes no item. Each counts only while nothing in the workspace may
/// define or rename a macro of its name.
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

/// The standard names [`super::wrapper`] reads, in
/// [`MacroDefinitions::suspect`] order.
const NAMES: [&str; 2] = ["Option", "Result"];

/// How many `include!`s of indexed files are followed from one file.
const MAX_INCLUDES: usize = 4;

type Tokens = Vec<(SyntaxKind, String)>;

/// Whether a module-level macro call of `source` (the owner's file at
/// `file`) may declare or import `std_type` in a module of that file.
pub(super) fn module_macro_may_bind(
    file: &Path,
    source: &str,
    std_type: &str,
    index: &RustIndex,
) -> bool {
    index.call_identity_memos.memo_flag(
        format!("macro-made-name {std_type} {}", file.display()),
        || may_bind(file, source, std_type, index),
    )
}

fn may_bind(file: &Path, source: &str, std_type: &str, index: &RustIndex) -> bool {
    if !source.contains('!') {
        return false;
    }
    editions(source)
        .into_iter()
        .any(|edition| may_bind_in(file, source, edition, std_type, index, 0))
}

/// The editions to read `source` under: a macro may be named `gen`, which
/// the current edition reserves, so such a file is also read as 2021.
fn editions(source: &str) -> Vec<ra_ap_syntax::Edition> {
    let mut editions = vec![ra_ap_syntax::Edition::CURRENT];
    let word = |text: &str| {
        text.chars()
            .next()
            .is_none_or(|c| !(c.is_alphanumeric() || c == '_'))
    };
    if source.match_indices("gen").any(|(at, _)| {
        word(&source[at + 3..])
            && source[..at]
                .chars()
                .next_back()
                .is_none_or(|c| !(c.is_alphanumeric() || c == '_'))
    }) {
        editions.push(ra_ap_syntax::Edition::Edition2021);
    }
    editions
}

fn may_bind_in(
    file: &Path,
    source: &str,
    edition: ra_ap_syntax::Edition,
    std_type: &str,
    index: &RustIndex,
    depth: usize,
) -> bool {
    let Some(slot) = NAMES.iter().position(|name| *name == std_type) else {
        return true;
    };
    let parsed = ast::SourceFile::parse(source, edition);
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
    let workspace = workspace_macro_text(index);
    let uses = flattened_use_paths(source);
    calls.iter().any(|call| {
        let Some(name) = called_name(call) else {
            return true;
        };
        let qualifier = call
            .path()
            .and_then(|path| path.qualifier())
            .map(|qualifier| qualifier.syntax().text().to_string().replace(' ', ""));
        // A standard macro that writes no type: nothing in the workspace or
        // the file's imports can have put another macro under its name.
        let standard = (EXPRESSION_MACROS.contains(&name.as_str()) || name == "thread_local")
            && qualifier
                .as_deref()
                .is_none_or(|text| matches!(text, "std" | "::std" | "core" | "::core"))
            && !workspace_may_define(workspace, &name)
            && !uses.iter().any(|import| {
                import.alias.is_none()
                    && import.path.rsplit("::").next().map(raw) == Some(name.as_str())
                    && !matches!(first_segment(&import.path), "std" | "core")
            });
        if standard {
            return false;
        }
        let arguments = call
            .token_tree()
            .map(|tree| tokens(tree.syntax()))
            .unwrap_or_default();
        if workspace.include_names.contains(&name) {
            // The included file's items land in this module: it may not
            // spell the name, and its own macro calls are read the same way.
            let Some(included) = included_file(file, &arguments, index) else {
                return true;
            };
            return depth >= MAX_INCLUDES
                || included.source.contains(std_type)
                || editions(&included.source).into_iter().any(|edition| {
                    may_bind_in(
                        included.path,
                        &included.source,
                        edition,
                        std_type,
                        index,
                        depth + 1,
                    )
                });
        }
        if workspace.suspect[slot] {
            return true;
        }
        if workspace_may_define(workspace, &name) && workspace.places_names {
            // Some matcher may take the name from any position.
            arguments
                .iter()
                .any(|(kind, text)| *kind == SyntaxKind::IDENT && raw(text) == std_type)
        } else {
            may_declare(&arguments, std_type, workspace)
        }
    })
}

/// The name a macro call ends in, without `r#`.
fn called_name(call: &ast::MacroCall) -> Option<String> {
    call.path()?
        .segment()?
        .name_ref()
        .map(|name| raw(name.text()).to_string())
}

fn raw(text: &str) -> &str {
    text.trim_start_matches("r#")
}

/// The first segment of a path, without a leading `::` or `r#`.
fn first_segment(path: &str) -> &str {
    raw(path
        .trim_start_matches("::")
        .split("::")
        .next()
        .unwrap_or(""))
}

/// Whether a macro of `name` may be one the workspace wrote: a
/// `macro_rules!` of the name, a `use .. as name`, or a macro that defines
/// macros.
fn workspace_may_define(workspace: &MacroDefinitions, name: &str) -> bool {
    workspace.defines_macros || workspace.defined.contains(name) || workspace.aliases.contains(name)
}

/// Whether macro text spells `std_type` where an expansion could declare or
/// import it. An occurrence is a plain type position, and so harmless, only
/// when all of these hold:
///
/// - the text holds no `use` or `extern` (an import may end in the name);
/// - it is not inside a group that may be the arguments of another macro: a
///   group after `!`, unless the macro called is a standard one that writes
///   no type, or a group after a metavariable (`$m $bang (..)`);
/// - it follows `::` (`fmt::Result`), or it is followed by `<` or `::` and
///   does not follow an item keyword, `as`, a metavariable (`$kw Option<T>`)
///   or the end of a repetition.
fn may_declare(
    tokens: &[(SyntaxKind, String)],
    std_type: &str,
    workspace: &MacroDefinitions,
) -> bool {
    let named = |at: usize| tokens[at].0 == SyntaxKind::IDENT && raw(&tokens[at].1) == std_type;
    if !(0..tokens.len()).any(named) {
        return false;
    }
    if tokens
        .iter()
        .any(|(kind, _)| matches!(kind, T![use] | T![extern]))
    {
        return true;
    }
    let kind = |at: Option<usize>| at.and_then(|at| tokens.get(at)).map(|token| token.0);
    let is_word = |at: Option<usize>| {
        kind(at).is_some_and(|kind| {
            kind == SyntaxKind::IDENT || kind.is_keyword(ra_ap_syntax::Edition::CURRENT)
        })
    };
    let metavariable =
        |at: Option<usize>| is_word(at) && kind(at.and_then(|at| at.checked_sub(1))) == Some(T![$]);
    let path_before = |at: usize| {
        kind(at.checked_sub(1)) == Some(T![::])
            || (kind(at.checked_sub(1)) == Some(T![:]) && kind(at.checked_sub(2)) == Some(T![:]))
    };
    let mut handed: Vec<bool> = Vec::new();
    for at in 0..tokens.len() {
        match tokens[at].0 {
            T!['('] | T!['['] | T!['{'] => {
                let before = at.checked_sub(1);
                let call = match kind(before) {
                    Some(T![!]) => {
                        let callee = before.and_then(|at| at.checked_sub(1));
                        let harmless = callee.is_some_and(|callee| {
                            let (kind, text) = &tokens[callee];
                            *kind == SyntaxKind::IDENT
                                && (EXPRESSION_MACROS.contains(&text.as_str())
                                    || text == "thread_local")
                                && !workspace_may_define(workspace, text)
                                && !metavariable(Some(callee))
                        });
                        !harmless
                    }
                    // `macro_rules! name { .. }`, and `$callee $bang ( .. )`.
                    _ => {
                        let back = |by: usize| at.checked_sub(by);
                        (is_word(before) && kind(back(2)) == Some(T![!]))
                            // The `!` is a metavariable after a callee: a
                            // name, another metavariable or a repetition.
                            || (metavariable(before)
                                && (kind(back(3)) == Some(SyntaxKind::IDENT)
                                    || metavariable(back(3))
                                    || matches!(kind(back(3)), Some(T![*] | T![+] | T![?] | T![')'])))) 
                            // The callee and `!` are one repetition.
                            || (matches!(kind(before), Some(T![*] | T![+] | T![?]))
                                && kind(back(2)) == Some(T![')']))
                    }
                };
                handed.push(call || handed.last().copied().unwrap_or(false));
            }
            T![')'] | T![']'] | T!['}'] => {
                handed.pop();
            }
            _ if named(at) => {
                if handed.last().copied().unwrap_or(false) {
                    return true;
                }
                if path_before(at) {
                    continue;
                }
                let generic_or_path = matches!(kind(Some(at + 1)), Some(T![<] | T![::]))
                    || (kind(Some(at + 1)) == Some(T![:]) && kind(Some(at + 2)) == Some(T![:]));
                let before = at.checked_sub(1);
                let declared = matches!(
                    kind(before),
                    Some(
                        T![struct]
                            | T![enum]
                            | T![type]
                            | T![trait]
                            | T![mod]
                            | T![as]
                            | T![')']
                            | T![*]
                            | T![+]
                            | T![?]
                    )
                ) || before
                    .is_some_and(|at| tokens[at].0 == SyntaxKind::IDENT && tokens[at].1 == "union")
                    || metavariable(before);
                if !generic_or_path || declared {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn workspace_macro_text(index: &RustIndex) -> &MacroDefinitions {
    index.call_identity_memos.macro_definitions(|| {
        let mut found = MacroDefinitions::default();
        found.include_names.insert("include".to_string());
        let mut renames: Vec<(String, String)> = Vec::new();
        for facts in index.files().values() {
            if !facts.source.contains(" as ") {
                continue;
            }
            for import in flattened_use_paths(&facts.source) {
                if let Some(alias) = import.alias {
                    let last = raw(import.path.rsplit("::").next().unwrap_or("")).to_string();
                    found.aliases.insert(raw(&alias).to_string());
                    renames.push((last, raw(&alias).to_string()));
                }
            }
        }
        // `use std::include as paste; use paste as again;`
        loop {
            let before = found.include_names.len();
            for (last, alias) in &renames {
                if found.include_names.contains(last) {
                    found.include_names.insert(alias.clone());
                }
            }
            if found.include_names.len() == before {
                break;
            }
        }
        let mut bodies: Vec<Tokens> = Vec::new();
        let mut unread_include = false;
        for (file, facts) in index.files().iter() {
            let source = &facts.source;
            let rules = source.contains("macro_rules");
            let includes = found
                .include_names
                .iter()
                .any(|name| source.contains(name.as_str()));
            if !rules && !includes {
                continue;
            }
            for edition in editions(source) {
                let parsed = ast::SourceFile::parse(source, edition);
                let root = parsed.syntax_node();
                for rule in root.descendants().filter_map(ast::MacroRules::cast) {
                    match rule.name() {
                        Some(name) => {
                            found.defined.insert(raw(name.text()).to_string());
                        }
                        None => found.defines_macros = true,
                    }
                    let body = rule
                        .token_tree()
                        .map(|tree| tokens(tree.syntax()))
                        .unwrap_or_default();
                    found.defines_macros |= spells(&body, "macro_rules");
                    bodies.push(body);
                }
                for call in root.descendants().filter_map(ast::MacroCall::cast) {
                    let Some(tree) = call.token_tree() else {
                        continue;
                    };
                    let arguments = tokens(tree.syntax());
                    // A definition spelled inside a call's arguments is tokens,
                    // not an item: it is not listed above.
                    if rules && spells(&arguments, "macro_rules") {
                        found.defines_macros = true;
                        bodies.push(arguments.clone());
                    }
                    if called_name(&call).is_some_and(|name| found.include_names.contains(&name)) {
                        unread_include |= include_is_unread(file, &arguments, index);
                    }
                }
            }
        }
        for body in &bodies {
            let named_include = body.windows(2).any(|pair| {
                pair[0].0 == SyntaxKind::IDENT
                    && found.include_names.contains(raw(&pair[0].1))
                    && pair[1].0 == T![!]
            });
            // What an expansion includes is resolved from the caller's file.
            unread_include |= named_include;
            found.places_names |= places_names(body);
        }
        for (slot, std_type) in NAMES.iter().enumerate() {
            found.suspect[slot] = unread_include
                || bodies
                    .iter()
                    .any(|body| may_declare(body, std_type, &found));
        }
        found
    })
}

/// Whether macro text places a metavariable where a declaration takes its
/// name, or holds an import beside a metavariable.
fn places_names(tokens: &[(SyntaxKind, String)]) -> bool {
    let kind = |at: Option<usize>| at.and_then(|at| tokens.get(at)).map(|token| token.0);
    let word = |at: Option<usize>| {
        kind(at).is_some_and(|kind| {
            kind == SyntaxKind::IDENT || kind.is_keyword(ra_ap_syntax::Edition::CURRENT)
        })
    };
    let metavariable = |at: usize| tokens[at].0 == T![$] && word(Some(at + 1));
    let mut any = false;
    for at in 0..tokens.len() {
        if !metavariable(at) {
            continue;
        }
        any = true;
        let before = at.checked_sub(1);
        let after_metavariable = word(before)
            && before
                .and_then(|at| at.checked_sub(1))
                .is_some_and(|at| tokens[at].0 == T![$]);
        if after_metavariable
            || matches!(
                kind(before),
                Some(
                    T![struct]
                        | T![enum]
                        | T![type]
                        | T![trait]
                        | T![mod]
                        | T![as]
                        | T![')']
                        | T![*]
                        | T![+]
                        | T![?]
                )
            )
            || before.is_some_and(|at| tokens[at].0 == SyntaxKind::IDENT && tokens[at].1 == "union")
        {
            return true;
        }
    }
    any && tokens
        .iter()
        .any(|(kind, _)| matches!(kind, T![use] | T![extern]))
}

/// The indexed file an `include!` with these arguments, in `file`, names
/// by a plain literal path.
fn included_file<'a>(
    file: &Path,
    arguments: &[(SyntaxKind, String)],
    index: &'a RustIndex,
) -> Option<Included<'a>> {
    let [_, (SyntaxKind::STRING, literal), _] = arguments else {
        return None;
    };
    let path = literal
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .filter(|path| !path.contains('\\'))?;
    let target = normalized(&file.parent().unwrap_or(Path::new("")).join(path));
    let (path, facts) = index.files().get_key_value(&target)?;
    Some(Included {
        path,
        source: facts.source.to_string(),
    })
}

struct Included<'a> {
    path: &'a Path,
    source: String,
}

/// Whether an `include!` with these arguments, in `file`, may bring in a
/// file the index does not hold. Such a file may define a macro. A path
/// built by another macro (`concat!(env!("OUT_DIR"), ..)`) is written at
/// build time and is not read.
fn include_is_unread(file: &Path, arguments: &[(SyntaxKind, String)], index: &RustIndex) -> bool {
    included_file(file, arguments, index).is_none() && !spells_bang(arguments)
}

fn spells_bang(tokens: &[(SyntaxKind, String)]) -> bool {
    tokens.iter().any(|(kind, _)| *kind == T![!])
}

/// `path` with `.` and `..` folded, as far as the text shows.
fn normalized(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// Whether tokens hold the identifier `word`.
fn spells(tokens: &[(SyntaxKind, String)], word: &str) -> bool {
    tokens
        .iter()
        .any(|(kind, text)| *kind == SyntaxKind::IDENT && text == word)
}

/// The tokens of `node`, comments and whitespace left out.
fn tokens(node: &SyntaxNode) -> Vec<(SyntaxKind, String)> {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .map(|token| (token.kind(), token.text().to_string()))
        .collect()
}
