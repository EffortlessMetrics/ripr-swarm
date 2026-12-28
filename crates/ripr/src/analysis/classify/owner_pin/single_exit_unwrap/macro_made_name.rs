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
//! - that call is `include!` (under any name) of a file outside the index
//!   named by a literal path, or of an indexed file that rebinds the name
//!   or has such a macro call itself; or
//! - its arguments may declare the name (see [`may_declare`]), spell
//!   `include`, or spell the name anywhere while the macro may be the
//!   workspace's and some workspace macro places a metavariable where a
//!   declaration takes its name (`struct $n`); or
//! - some workspace macro text may declare the name, spells `include`, or
//!   a file outside the index is included by a literal path.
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
                // A path built by another macro names a file written at
                // build time, which is not read.
                return !spells_bang(&arguments);
            };
            return depth >= MAX_INCLUDES
                || super::file_rebinds_prelude_name(&included.source, std_type)
                || (included.source.contains(std_type)
                    && may_declare(
                        &tokens(&ast::SourceFile::parse(&included.source, edition).syntax_node()),
                        std_type,
                        workspace,
                    ))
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
        // `include` handed over by name (`run!(include, "o.inc")`).
        if workspace.suspect[slot]
            || arguments.iter().any(|(kind, text)| {
                *kind == SyntaxKind::IDENT && workspace.include_names.contains(raw(text))
            })
        {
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

/// Macro text (a definition's token tree, or a call's arguments) read for
/// what an expansion of it can put in front of a token.
struct Text<'a> {
    tokens: &'a [(SyntaxKind, String)],
    /// Per closing-repetition operator (`*`, `+`, `?` after `$( .. )` and an
    /// optional separator): the repetition's `(` and `)`.
    repetition_ends: Vec<Option<(usize, usize)>>,
    /// Per `(` of a `$( .. )`: its `)` and separator.
    repetition_opens: Vec<Option<(usize, Option<usize>)>>,
    /// Metavariables some matcher binds as `ident` or `tt`, the fragments
    /// that can carry a keyword or a name. One bound no other way is not
    /// listed in `plain`.
    plain: Vec<&'a str>,
    /// Metavariables every matcher binds as the whole of a repetition with
    /// no separator (`$($t:tt)*`): written back as `$($t)*`, their tokens
    /// keep the order the arguments had.
    in_order: Vec<&'a str>,
}

/// What may stand right before a token of an expansion.
enum Before {
    /// These tokens of the text, or nothing.
    Tokens(Vec<usize>),
    /// A fragment that may be any word.
    AnyWord,
}

const FOLLOW_REPETITIONS: usize = 12;

impl<'a> Text<'a> {
    fn new(tokens: &'a [(SyntaxKind, String)]) -> Self {
        let mut repetition_ends = vec![None; tokens.len()];
        let mut repetition_opens = vec![None; tokens.len()];
        let mut open = Vec::new();
        let is_op = |at: usize| {
            tokens
                .get(at)
                .is_some_and(|token| matches!(token.0, T![*] | T![+] | T![?]))
        };
        for at in 0..tokens.len() {
            match tokens[at].0 {
                T!['('] | T!['['] | T!['{'] => open.push(at),
                T![')'] | T![']'] | T!['}'] => {
                    let Some(start) = open.pop() else {
                        continue;
                    };
                    let repeats = tokens[start].0 == T!['(']
                        && start.checked_sub(1).is_some_and(|at| tokens[at].0 == T![$]);
                    if !repeats {
                        continue;
                    }
                    let (separator, op) = if is_op(at + 1) {
                        (None, at + 1)
                    } else if is_op(at + 2) {
                        (Some(at + 1), at + 2)
                    } else {
                        continue;
                    };
                    repetition_ends[op] = Some((start, at));
                    repetition_opens[start] = Some((at, separator));
                }
                _ => {}
            }
        }
        // `$name:fragment` in a matcher.
        let mut wordy = Vec::new();
        let mut plain = Vec::new();
        let mut in_order = Vec::new();
        let mut split = Vec::new();
        for at in 0..tokens.len().saturating_sub(3) {
            if tokens[at].0 == T![$] && tokens[at + 2].0 == T![:] && tokens[at + 3].0 != T![:] {
                let name = tokens[at + 1].1.as_str();
                let whole = at >= 2
                    && tokens[at - 1].0 == T!['(']
                    && tokens[at - 2].0 == T![$]
                    && tokens.get(at + 4).is_some_and(|close| close.0 == T![')'])
                    && is_op(at + 5);
                if whole {
                    in_order.push(name);
                } else {
                    split.push(name);
                }
                if matches!(tokens[at + 3].1.as_str(), "ident" | "tt") {
                    wordy.push(name);
                } else {
                    plain.push(name);
                }
            }
        }
        plain.retain(|name| !wordy.contains(name));
        in_order.retain(|name| !split.contains(name));
        Self {
            tokens,
            repetition_ends,
            repetition_opens,
            plain,
            in_order,
        }
    }

    fn kind(&self, at: Option<usize>) -> Option<SyntaxKind> {
        at.and_then(|at| self.tokens.get(at)).map(|token| token.0)
    }

    fn is_word(&self, at: Option<usize>) -> bool {
        self.kind(at).is_some_and(|kind| {
            kind == SyntaxKind::IDENT || kind.is_keyword(ra_ap_syntax::Edition::CURRENT)
        })
    }

    /// Whether the word at `at` is a metavariable's name (`$name`).
    fn metavariable(&self, at: Option<usize>) -> bool {
        self.is_word(at) && self.kind(at.and_then(|at| at.checked_sub(1))) == Some(T![$])
    }

    /// A metavariable that may expand to any word: not `$crate`, and not
    /// one every matcher binds as a type, expression or other fragment that
    /// is no bare keyword or name.
    fn any_word(&self, at: Option<usize>) -> bool {
        self.metavariable(at)
            && at.is_some_and(|at| {
                let name = self.tokens[at].1.as_str();
                name != "crate" && !self.plain.contains(&name)
            })
    }

    /// What may stand right before the token at `at` in an expansion.
    fn before(&self, at: usize, depth: usize) -> Before {
        let Some(previous) = at.checked_sub(1) else {
            return Before::Tokens(Vec::new());
        };
        if depth > FOLLOW_REPETITIONS {
            return Before::AnyWord;
        }
        let mut found = Vec::new();
        let mut join = |before: Before| match before {
            Before::Tokens(tokens) => {
                found.extend(tokens);
                true
            }
            Before::AnyWord => false,
        };
        if let Some((open, close)) = self.repetition_ends[previous] {
            // After a repetition: its last token, or what stood before it.
            let known = join(self.before(close, depth + 1))
                && open
                    .checked_sub(1)
                    .is_none_or(|dollar| join(self.before(dollar, depth + 1)));
            return if known {
                Before::Tokens(found)
            } else {
                Before::AnyWord
            };
        }
        if let Some((close, separator)) = self.repetition_opens[previous] {
            // First in a repetition: what stood before it, or the previous
            // round's separator or last token.
            let known = previous
                .checked_sub(1)
                .is_none_or(|dollar| join(self.before(dollar, depth + 1)))
                && match separator {
                    Some(separator) => {
                        found.push(separator);
                        true
                    }
                    // `$($t)*` of an in-order metavariable: the previous
                    // round's token stood before this one in the arguments.
                    None if close == previous + 3
                        && self
                            .in_order
                            .contains(&self.tokens[previous + 2].1.as_str()) =>
                    {
                        true
                    }
                    None => join(self.before(close, depth + 1)),
                };
            return if known {
                Before::Tokens(found)
            } else {
                Before::AnyWord
            };
        }
        if self.any_word(Some(previous)) {
            return Before::AnyWord;
        }
        Before::Tokens(vec![previous])
    }

    /// Whether the token at `at` may follow a keyword that declares it
    /// (`with_use`: or one that imports the path it starts).
    fn may_be_declared(&self, at: usize, with_use: bool) -> bool {
        match self.before(at, 0) {
            Before::AnyWord => true,
            Before::Tokens(tokens) => tokens.into_iter().any(|at| {
                let (kind, text) = &self.tokens[at];
                matches!(kind, T![struct] | T![enum] | T![type] | T![trait] | T![mod])
                    || (*kind == SyntaxKind::IDENT && text == "union")
                    || (with_use && matches!(kind, T![use] | T![as]))
            }),
        }
    }

    /// Where the path ending in the token at `at` starts (`a::b::Name`).
    fn path_start(&self, at: usize) -> usize {
        let mut start = at;
        while start >= 2 && self.tokens[start - 1].0 == T![:] && self.tokens[start - 2].0 == T![:] {
            start -= 2;
            // A segment before the `::`: a word, or `$name`.
            // A metavariable that may be any word is no segment: it may be
            // the `use` in front of a path that starts at `::`.
            if start >= 1 && self.is_word(Some(start - 1)) && !self.any_word(Some(start - 1)) {
                start -= 1;
                if start >= 1 && self.tokens[start - 1].0 == T![$] {
                    start -= 1;
                }
            } else {
                break;
            }
        }
        start
    }

    /// Per token, whether it sits in an import: from `use` or `extern crate`
    /// to the next `;`.
    fn imports(&self) -> Vec<bool> {
        let mut inside = false;
        self.tokens
            .iter()
            .enumerate()
            .map(|(at, (kind, _))| {
                if *kind == T![use]
                    || (*kind == T![extern] && self.kind(Some(at + 1)) == Some(T![crate]))
                {
                    inside = true;
                } else if *kind == T![;] {
                    inside = false;
                }
                inside
            })
            .collect()
    }

    /// Per token, whether it sits in a group that may be the arguments of
    /// another macro: a group after `!`, unless the macro called is a
    /// standard one that writes no type, a `macro_rules! name { .. }`, or a
    /// group after a metavariable that may be the `!` of a call.
    fn handed(&self, workspace: &MacroDefinitions) -> Vec<bool> {
        let mut open: Vec<bool> = Vec::new();
        let mut out = Vec::with_capacity(self.tokens.len());
        for at in 0..self.tokens.len() {
            match self.tokens[at].0 {
                T!['('] | T!['['] | T!['{'] => {
                    let before = at.checked_sub(1);
                    let back = |by: usize| at.checked_sub(by);
                    let call = match self.kind(before) {
                        Some(T![!]) => !back(2).is_some_and(|callee| {
                            let (kind, text) = &self.tokens[callee];
                            *kind == SyntaxKind::IDENT
                                && (EXPRESSION_MACROS.contains(&text.as_str())
                                    || text == "thread_local")
                                && !workspace_may_define(workspace, text)
                                && !self.metavariable(Some(callee))
                        }),
                        _ => {
                            (self.is_word(before) && self.kind(back(2)) == Some(T![!]))
                                || (self.any_word(before)
                                    && (self.kind(back(3)) == Some(SyntaxKind::IDENT)
                                        || self.metavariable(back(3))
                                        || back(3)
                                            .is_some_and(|at| self.repetition_ends[at].is_some())))
                                || before.is_some_and(|at| self.repetition_ends[at].is_some())
                        }
                    };
                    out.push(open.last().copied().unwrap_or(false));
                    open.push(call || open.last().copied().unwrap_or(false));
                }
                T![')'] | T![']'] | T!['}'] => {
                    open.pop();
                    out.push(open.last().copied().unwrap_or(false));
                }
                _ => out.push(open.last().copied().unwrap_or(false)),
            }
        }
        out
    }
}

/// Whether macro text spells `std_type` where an expansion could declare or
/// import it, or holds a glob import that could bring it in. An occurrence
/// of the name is a plain type position, and so harmless, only when all of
/// these hold:
///
/// - it is not inside an import (`use ..;`, `extern crate ..;`);
/// - it is not inside a group that may be the arguments of another macro
///   (see [`Text::handed`]) while some workspace macro places a
///   metavariable as a declared name;
/// - nothing that may stand before it, or before the path it ends, in an
///   expansion is an item keyword or a fragment that may be one: the text
///   is followed back through repetitions and metavariables;
/// - written without a path, it is followed by `<` or `::`.
fn may_declare(
    tokens: &[(SyntaxKind, String)],
    std_type: &str,
    workspace: &MacroDefinitions,
) -> bool {
    if spells_glob(tokens) {
        return true;
    }
    let named = |at: usize| tokens[at].0 == SyntaxKind::IDENT && raw(&tokens[at].1) == std_type;
    if !(0..tokens.len()).any(named) {
        return false;
    }
    let text = Text::new(tokens);
    let imports = text.imports();
    let handed = text.handed(workspace);
    (0..tokens.len()).filter(|at| named(*at)).any(|at| {
        // Arguments of another macro reach a declaration only through a
        // macro that places a metavariable as a name; without one they stay
        // in the order written here.
        if imports[at] || (handed[at] && workspace.places_names) {
            return true;
        }
        let start = text.path_start(at);
        if start != at {
            return text.may_be_declared(start, true);
        }
        let generic_or_path = text.kind(Some(at + 1)) == Some(T![<])
            || (text.kind(Some(at + 1)) == Some(T![:]) && text.kind(Some(at + 2)) == Some(T![:]));
        !generic_or_path || text.may_be_declared(at, false)
    })
}

fn workspace_macro_text(index: &RustIndex) -> &MacroDefinitions {
    index.call_identity_memos.macro_definitions(|| {
        let mut found = MacroDefinitions::default();
        found.include_names.insert("include".to_string());
        let mut renames: Vec<(String, String)> = Vec::new();
        for facts in index.files().values() {
            if !facts.source.contains("as") {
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
            // What an expansion includes is resolved from the caller's
            // file, so it is not looked up. A path built by another macro
            // is written at build time.
            let named_include = (0..body.len()).any(|at| {
                body[at].0 == SyntaxKind::IDENT
                    && found.include_names.contains(raw(&body[at].1))
                    && !(body.get(at + 1).is_some_and(|next| next.0 == T![!])
                        && body
                            .get(at + 3)
                            .is_some_and(|path| path.0 == SyntaxKind::IDENT)
                        && body.get(at + 4).is_some_and(|bang| bang.0 == T![!]))
            });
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
/// name (`struct $n`, also through a repetition or after a fragment that may
/// be the keyword), or inside an import.
fn places_names(tokens: &[(SyntaxKind, String)]) -> bool {
    let text = Text::new(tokens);
    let imports = text.imports();
    (1..tokens.len()).any(|at| {
        // `$name:fragment` is a matcher's binding, not a use.
        let binding = tokens.get(at + 1).is_some_and(|next| next.0 == T![:])
            && tokens.get(at + 2).is_some_and(|next| {
                next.0 == SyntaxKind::IDENT || next.0.is_keyword(ra_ap_syntax::Edition::CURRENT)
            })
            && tokens.get(at + 3).is_none_or(|next| next.0 != T![:]);
        text.any_word(Some(at)) && !binding && (imports[at] || text.may_be_declared(at - 1, false))
    })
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

/// Whether tokens hold a glob import that may bring a name in: `::*`, other
/// than `super::*` and `self::*` (the reading `file_rebinds_prelude_name`
/// gives a glob written in the file).
fn spells_glob(tokens: &[(SyntaxKind, String)]) -> bool {
    (2..tokens.len()).any(|at| {
        tokens[at].0 == T![*]
            && tokens[at - 1].0 == T![:]
            && tokens[at - 2].0 == T![:]
            && !(at >= 3
                && matches!(tokens[at - 3].0, T![super] | T![self])
                && !(at >= 4 && tokens[at - 4].0 == T![:]))
    })
}

/// Whether tokens hold the identifier `word`.
fn spells(tokens: &[(SyntaxKind, String)], word: &str) -> bool {
    tokens
        .iter()
        .any(|(kind, text)| *kind == SyntaxKind::IDENT && text == word)
}

/// The tokens of `node`, comments and whitespace left out, with `::` as
/// the two `:` a macro's token tree holds.
fn tokens(node: &SyntaxNode) -> Vec<(SyntaxKind, String)> {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .flat_map(|token| {
            if token.kind() == T![::] {
                vec![(T![:], ":".to_string()), (T![:], ":".to_string())]
            } else {
                vec![(token.kind(), token.text().to_string())]
            }
        })
        .collect()
}
