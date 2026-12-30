//! #7985: whether a test file's macro invocations may define an item named
//! like the owner.
//!
//! A bare call `suit_color('S')` reaches the owner only when nothing in the
//! test file rebinds the name. A same-file `macro_rules!` that spells
//! `fn suit_color(..)` and an item- or statement-position invocation of it
//! put a different `suit_color` in scope, but the macro's expansion is not
//! in the index, so no `fn` twin is recorded. This reads the macro
//! definitions and invocations directly and answers conservatively: the
//! name may be rebound when
//!
//! - an invoked local `macro_rules!` declares an item of the name
//!   (`fn`/`const`/`static`/`struct`/`enum`/`type`/`trait`/`mod`, or
//!   `use .. as name`);
//! - an invoked local `macro_rules!` declares an item through a fragment
//!   binder (`fn $name`) and an invocation mentions the name; or
//! - an item-position invocation of a non-local macro passes the name as a
//!   bare argument (`emit!(suit_color)`, `emit!(inner!(suit_color))`) or
//!   declares an item there (`emit!(fn suit_color() {})`). A call, path or method
//!   use, or a mention nested in a braced body (`proptest! { fn t() {
//!   f(suit_color(1)); } }`), binds nothing; or
//! - a statement-position invocation of a non-local macro spells an item
//!   declaration of the name in its arguments (`emit!(fn suit_color() {});`
//!   inside a test body, #8467). The expansion is unread, so whether the item
//!   lands in the body is not known and the name counts as possibly rebound.
//!   A bare mention or a call there (`emit!(suit_color(1));`) declares
//!   nothing.
//!
//! The answer rides the shared same-name gate: both
//! `ProbeContext::test_file_imports_foreign_callee_name` (memoized) and
//! `reveal::file_imports_foreign_callee_name` (helper-hop, owner-pin and
//! activation callers) consult it.
//!
//! Known limit: an invocation nested inside another `macro_rules!`
//! definition's body (a macro that expands to `fake!();`) is not read as an
//! invocation, so a definition reached only that way is not seen. The
//! defining macro's own file is the only scope read; a macro defined in
//! another file or crate is read only through an invocation's arguments.
//!
//! An expression macro that merely calls the name (`assert_eq!(f(..))`) and
//! a macro that defines other names rebind nothing. An unparsable file that
//! holds a `macro_rules!` is undecided and answers that it may rebind.

use super::reveal::contains_as_whole_word;
use crate::analysis::extract::mask_comments_and_strings;
use ra_ap_syntax::{AstNode, ast, ast::HasName};

const ITEM_KEYWORDS: [&str; 8] = [
    "fn", "const", "static", "struct", "enum", "type", "trait", "mod",
];

#[cfg(test)]
thread_local! {
    /// Scans performed on this thread (#9086 work-unit regression pin).
    pub(in crate::analysis) static SCAN_COUNT: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// One parse of a file's macro definitions and its item- or statement-position
/// invocations, so asking about many names parses the file once.
#[derive(Clone, Debug)]
pub(in crate::analysis) enum MacroSites {
    /// Unparsable: undecided exactly when the file holds a `macro_rules!`.
    Unparsed { has_macro_rules: bool },
    Parsed {
        definitions: Vec<(String, String)>,
        /// (macro name, masked arguments, item position, statement position,
        /// qualified path, start offset)
        invocations: Vec<(String, String, bool, bool, bool, u32)>,
    },
}

impl MacroSites {
    pub(in crate::analysis) fn scan(source: &str) -> Self {
        #[cfg(test)]
        SCAN_COUNT.with(|count| count.set(count.get() + 1));
        let Some(parse) = crate::analysis::syntax::parse_clean_source_file(source) else {
            return Self::Unparsed {
                has_macro_rules: mask_comments_and_strings(source).contains("macro_rules!"),
            };
        };
        let mut definitions = Vec::new();
        let mut invocations = Vec::new();
        for node in parse.tree().syntax().descendants() {
            if let Some(rules) = ast::MacroRules::cast(node.clone()) {
                if let Some(macro_name) = rules.name() {
                    definitions.push((
                        macro_name.text().to_string(),
                        mask_comments_and_strings(&rules.syntax().text().to_string()),
                    ));
                }
                continue;
            }
            let Some(call) = ast::MacroCall::cast(node.clone()) else {
                continue;
            };
            let Some(path) = call.path() else {
                continue;
            };
            let Some(macro_name) = path
                .segment()
                .and_then(|segment| segment.name_ref())
                .map(|segment| segment.text().to_string())
            else {
                continue;
            };
            let qualified = path.qualifier().is_some();
            let arguments = call
                .token_tree()
                .map(|tree| mask_comments_and_strings(&tree.syntax().text().to_string()))
                .unwrap_or_default();
            let item_position = node.parent().is_some_and(|parent| {
                ast::SourceFile::can_cast(parent.kind())
                    || ast::ItemList::can_cast(parent.kind())
                    || ast::MacroItems::can_cast(parent.kind())
            });
            let statement_position = node.parent().is_some_and(|parent| {
                ast::MacroStmts::can_cast(parent.kind())
                    || ast::MacroExpr::can_cast(parent.kind())
                        && parent.parent().is_some_and(|holder| {
                            ast::ExprStmt::can_cast(holder.kind())
                                || ast::StmtList::can_cast(holder.kind())
                        })
            });
            if item_position || statement_position {
                invocations.push((
                    macro_name,
                    arguments,
                    item_position,
                    statement_position,
                    qualified,
                    call.syntax().text_range().start().into(),
                ));
            }
        }
        Self::Parsed {
            definitions,
            invocations,
        }
    }

    /// Whether the file invokes a macro at item or statement position whose
    /// definition is not in this file, so expansion may emit unread items
    /// (#7160).
    pub(in crate::analysis) fn has_non_local_defining_invocation(&self) -> bool {
        match self {
            Self::Unparsed { has_macro_rules } => *has_macro_rules,
            Self::Parsed {
                definitions,
                invocations,
            } => invocations
                .iter()
                .any(|(macro_name, _, item_position, _, qualified, _)| {
                    if !item_position {
                        return false;
                    }
                    let local_for_unqualified =
                        !qualified && definitions.iter().any(|(defined, _)| defined == macro_name);
                    !local_for_unqualified && !STD_EXPRESSION_MACROS.contains(&macro_name.as_str())
                }),
        }
    }

    /// Whether an item- or statement-position macro invocation may splice an
    /// item the scan does not read. Standard expression macros keep ordinary
    /// assertions and formatting from closing the read, unless the file itself
    /// may have rebound that macro name; every other macro in either position
    /// is unknown because its expansion can contain a `use` item.
    pub(in crate::analysis) fn may_splice_items(&self) -> bool {
        match self {
            Self::Unparsed { has_macro_rules } => *has_macro_rules,
            Self::Parsed {
                definitions,
                invocations,
            } => invocations.iter().any(|invocation| {
                // Read by position, so a field added at the end changes nothing here.
                let macro_name = &invocation.0;
                let (item_position, statement_position) = (invocation.2, invocation.3);
                let qualified = invocation.4;
                if !item_position && !statement_position {
                    return false;
                }
                let trusted_unqualified_std = !qualified
                    && STD_EXPRESSION_MACROS.contains(&macro_name.as_str())
                    && !definitions.iter().any(|(defined, _)| defined == macro_name);
                !trusted_unqualified_std
            }),
        }
    }

    /// Whether the file's macro invocations may define an item named `name`.
    pub(in crate::analysis) fn may_define(&self, name: &str) -> bool {
        self.may_define_beside(name, None)
    }

    /// [`Self::may_define`] without the invocation starting at
    /// `own_invocation`: the owner-macro invocation that generates the owner
    /// itself (RIPR-SPEC-0197, #9478) defines the owner, not a rival of it.
    /// Every other invocation still counts.
    pub(in crate::analysis) fn may_define_beside(
        &self,
        name: &str,
        own_invocation: Option<u32>,
    ) -> bool {
        let name = name.strip_prefix("r#").unwrap_or(name);
        if name.is_empty() {
            return false;
        }
        let (definitions, invocations) = match self {
            Self::Unparsed { has_macro_rules } => return *has_macro_rules,
            Self::Parsed {
                definitions,
                invocations,
            } => (definitions, invocations),
        };
        invocations
            .iter()
            .filter(|invocation| Some(invocation.5) != own_invocation)
            .any(
                |(macro_name, arguments, item_position, statement_position, _qualified, _start)| {
                    let mentions_name = contains_as_whole_word(arguments, name);
                    let bare_item_argument =
                        *item_position && passes_name_as_bare_argument(arguments, name);
                    let declares_in_arguments = declares_item_named(arguments, name);
                    let local = definitions
                        .iter()
                        .filter(|(defined, _)| defined == macro_name)
                        .collect::<Vec<_>>();
                    if local.is_empty() {
                        // An unread expansion can only receive the name through its
                        // arguments. An item-position call defines items for the
                        // whole file, so a bare name is enough there. A
                        // statement-position call (#8467) counts only when its
                        // arguments spell an item declaration of the name: a
                        // bare mention or a call is ordinary expression use.
                        // A std expression macro defines no item; a body fragment
                        // (the helper-hop fallback source) parses its statement
                        // macros at "item position".
                        let spelled_statement_item = *statement_position && declares_in_arguments;
                        return (bare_item_argument || spelled_statement_item)
                            && !STD_EXPRESSION_MACROS.contains(&macro_name.as_str());
                    }
                    local.iter().any(|(_, definition)| {
                        declares_item_named(definition, name)
                            || mentions_name && declares_item_through_binder(definition)
                            || declares_in_arguments && forwards_arguments_verbatim(definition)
                    })
                },
            )
    }
}

/// Whether the file's macro invocations may define an item named `name`.
pub(in crate::analysis) fn macro_may_define_item_named(source: &str, name: &str) -> bool {
    // #9217: every parsed "may define" route needs a `!` and the queried name
    // in the text. Return the exact answer without parsing when those are
    // already absent. An unparsable file that holds `macro_rules!` stays
    // undecided, so a missing name does not skip when `macro_rules!` is present.
    if !source.contains('!') {
        return false;
    }
    let name = name.strip_prefix("r#").unwrap_or(name);
    if name.is_empty() {
        return false;
    }
    if !contains_as_whole_word(source, name) && !source.contains("macro_rules!") {
        return false;
    }
    // One scan answers every name. The helper-entry gate asks once per
    // distinct entry name, so a diff that changes many functions of one file
    // re-parsed that file once per changed function (#11738); within a run
    // memo scope the file is scanned once.
    crate::analysis::syntax::run_memo::memoize(
        crate::analysis::syntax::run_memo::Product::MacroSites,
        0,
        source,
        || std::rc::Rc::new(MacroSites::scan(source)),
    )
    .may_define(name)
}

/// Whether the file invokes an item- or statement-position macro whose
/// expansion may splice items, riding the same per-file scan memo as
/// [`macro_may_define_item_named`].
pub(in crate::analysis) fn macro_may_splice_items(source: &str) -> bool {
    if !source.contains('!') {
        return false;
    }
    crate::analysis::syntax::run_memo::memoize(
        crate::analysis::syntax::run_memo::Product::MacroSites,
        0,
        source,
        || std::rc::Rc::new(MacroSites::scan(source)),
    )
    .may_splice_items()
}

/// Whether the file invokes an item- or statement-position macro whose body
/// is not in the indexed source, so it may emit items the scan never reads
/// (#7160).
pub(in crate::analysis) fn file_has_non_local_defining_macro_invocation(source: &str) -> bool {
    if !source.contains('!') {
        return false;
    }
    MacroSites::scan(source).has_non_local_defining_invocation()
}

/// Whether the invocation's top-level arguments pass `name` as a bare
/// identifier (`emit!(name)`, `emit!(name, u8)`), not as a call, path
/// segment or method receiver, and not nested inside a braced, bracketed or
/// parenthesized group such as a `proptest! { .. }` body that merely calls it.
fn passes_name_as_bare_argument(masked_arguments: &str, name: &str) -> bool {
    let trimmed = masked_arguments.trim();
    let inner = trimmed
        .strip_prefix(['(', '[', '{'])
        .and_then(|rest| rest.strip_suffix([')', ']', '}']))
        .unwrap_or(trimmed);
    // Keep top-level characters; a nested group collapses to one `(` marker.
    // A group opened by a macro call (`inner!(..)`) is transparent: its
    // arguments are read as if they were top-level, because the inner macro
    // may forward them as items.
    let mut top_level = String::new();
    let mut open_groups: Vec<bool> = Vec::new();
    for character in inner.chars() {
        let collecting = open_groups.iter().all(|transparent| *transparent);
        match character {
            '(' | '[' | '{' => {
                let transparent = collecting && top_level.trim_end().ends_with('!');
                if collecting {
                    top_level.push('(');
                }
                open_groups.push(transparent);
            }
            ')' | ']' | '}' => {
                open_groups.pop();
            }
            _ if collecting => top_level.push(character),
            _ => {}
        }
    }
    let word_edge =
        |c: Option<char>| c.is_none_or(|c| !(crate::analysis::is_name_letter(c) || c == '_'));
    top_level.match_indices(name).any(|(at, _)| {
        let end = at + name.len();
        let before = top_level[..at].trim_end();
        let after = top_level[end..].trim_start();
        if !word_edge(top_level[..at].chars().next_back())
            || !word_edge(top_level[end..].chars().next())
        {
            return false;
        }
        // `fn name(..)` inside an argument declares the name; it is not a call.
        if follows_item_keyword(before) {
            return true;
        }
        !before.ends_with("::")
            && !before.ends_with('.')
            && !after.starts_with('(')
            && !after.starts_with("::")
            && !after.starts_with('.')
    })
}

/// Whether the text ends in an item keyword (`fn`, `static mut`, ..) as a
/// whole word, so the identifier after it is being declared.
fn follows_item_keyword(before: &str) -> bool {
    let tokens = identifier_tokens(before);
    let ends_on_word = before
        .chars()
        .next_back()
        .is_some_and(|c| crate::analysis::is_name_letter(c) || c == '_');
    ends_on_word
        && tokens.last().is_some_and(|last| {
            ITEM_KEYWORDS.contains(last)
                || *last == "mut" && tokens.iter().rev().nth(1) == Some(&"static")
        })
}

/// Whether a local macro's transcriber can re-emit caller tokens untouched
/// (`$($t:tt)*` / `$i:item` forwarded as `$($t)*` / `$i`), so an item the
/// caller spells in the arguments is defined for the file.
fn forwards_arguments_verbatim(masked_definition: &str) -> bool {
    let squeezed = masked_definition
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("");
    let Some((matcher, transcriber)) = squeezed.split_once("=>") else {
        return false;
    };
    (matcher.contains(":tt") || matcher.contains(":item")) && transcriber.contains('$')
}

/// Standard-library macros that expand to expressions or statements and
/// never define an item. A file-local `macro_rules!` of the same name is
/// handled by the local-definition branch before this list is consulted.
///
/// `include!` is deliberately absent: at item position it expands to the
/// items of the included file, so it stays an unread defining invocation.
/// `include_str!` and `include_bytes!` expand to a literal.
pub(super) const STD_EXPRESSION_MACROS: &[&str] = &[
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "matches",
    "format",
    "format_args",
    "print",
    "println",
    "eprint",
    "eprintln",
    "write",
    "writeln",
    "vec",
    "dbg",
    "panic",
    "todo",
    "unimplemented",
    "unreachable",
    "concat",
    "stringify",
    "include_str",
    "include_bytes",
    "env",
    "option_env",
    "cfg",
    "line",
    "file",
    "column",
    "module_path",
];

/// Whether masked macro text spells an item declaration of `name`.
fn declares_item_named(masked: &str, name: &str) -> bool {
    let tokens = identifier_tokens(masked);
    imports_name(masked, name)
        || tokens.windows(2).enumerate().any(|(index, pair)| {
            let named = |token: &str| token.strip_prefix("r#").unwrap_or(token) == name;
            let keyword_then_name = ITEM_KEYWORDS.contains(&pair[0]) && named(pair[1]);
            let mutable_static =
                pair[0] == "mut" && named(pair[1]) && index > 0 && tokens[index - 1] == "static";
            let renamed_import = pair[0] == "as" && named(pair[1]);
            keyword_then_name || mutable_static || renamed_import
        })
}

/// Whether masked text holds a plain import that binds `name`
/// (`use other::name;`, `use other::{a, name};`). A rename (`name as x`) binds
/// the new name and a mid-path segment (`use name::x;`) binds `x`.
fn imports_name(masked: &str, name: &str) -> bool {
    let word_edge =
        |c: Option<char>| c.is_none_or(|c| !(crate::analysis::is_name_letter(c) || c == '_'));
    masked.match_indices("use").any(|(at, _)| {
        if !word_edge(masked[..at].chars().next_back())
            || !word_edge(masked[at + 3..].chars().next())
        {
            return false;
        }
        let statement = masked[at + 3..].split(';').next().unwrap_or_default();
        statement.match_indices(name).any(|(found, _)| {
            let end = found + name.len();
            word_edge(statement[..found].chars().next_back())
                && word_edge(statement[end..].chars().next())
                && statement[end..]
                    .trim_start()
                    .chars()
                    .next()
                    .is_none_or(|next| next == ',' || next == '}')
        })
    })
}

/// Whether masked macro text declares an item whose name is a fragment
/// binder (`fn $name`, `static mut $name`, `use .. as $name`), so the
/// invocation chooses the name.
fn declares_item_through_binder(masked: &str) -> bool {
    let squeezed = masked.split_whitespace().collect::<Vec<_>>().join(" ");
    ITEM_KEYWORDS
        .iter()
        .map(|keyword| format!("{keyword} $"))
        .chain(["static mut $".to_string(), " as $".to_string()])
        .any(|needle| {
            squeezed.match_indices(&needle).any(|(at, _)| {
                needle.starts_with(' ')
                    || squeezed[..at].chars().next_back().is_none_or(|before| {
                        !(crate::analysis::is_name_letter(before) || before == '_')
                    })
            })
        })
}

pub(super) fn identifier_tokens(masked: &str) -> Vec<&str> {
    masked
        .split(|character: char| !(crate::analysis::is_name_letter(character) || character == '_'))
        .filter(|token| !token.is_empty())
        .collect()
}

#[cfg(test)]
mod tests;
