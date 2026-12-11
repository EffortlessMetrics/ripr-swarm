//! A field printed by its type's `Display` impl (#18826).
//!
//! `assert_eq!(Version::new(1, 2, 3).to_string(), "1.2.3")` observes the
//! `minor` the constructor stores when `Display::fmt` writes `self.minor`
//! through a `{}` placeholder, unconditionally. This module reads the
//! formatter side: whether the one `Display` impl of `type_name` is
//! `fn fmt(&self, f) { write!(f, "<template>", .., self.field, ..) }` with
//! plain `{}` placeholders, every argument a primitive-integer field read by
//! value, and no other statement. It then renders the template for the call's
//! literal arguments on both versions of the constructor ([`DisplayPin`]): the
//! pin credits only an expected string equal to exactly one of the two
//! renderings, the convention of `ClosedChange::pin_discriminates`. Whether a
//! test calls the constructor and whether the diff changes only the one line
//! are the pin's other gates, as is [`DisplayPin::sources_unchanged`]: the
//! diff must change no other line of the files holding the `Display` impl or
//! the type definition, or the "before" rendering would read the new template.
//!
//! Anything else fails closed: a second `fmt`, a conditional or delegated
//! body, a field read through an expression or a method, a width, precision,
//! name or position in the template, a `Display` that is not the standard
//! library's, a rebound `write!`, a cfg-gated impl or a derived or
//! hand-written `Debug` (a `{:?}` rendering is not read here). The caller
//! also refuses when a cfg may drop a file holding the impl or the type
//! ([`DisplayPin::sources`]) and, for the `.to_string()` spelling, when the
//! test's file may bring another `to_string` into scope
//! ([`file_keeps_standard_to_string`]).

use super::super::owner_value::ClosedChange;
use super::declares_type;
use super::helper_arguments::string_contents;
use super::{
    FunctionContainer, FunctionSummary, INTEGER_TYPES, RustIndex, declaring_file_rebinds,
    indexed_item_nesting, parse_clean_source_file, workspace_declares_trait,
};
use crate::analysis::classify::ChangedLineCounts;
use crate::analysis::classify::related_tests::{
    display_dispatch_is_unambiguous, impl_self_type_name, impl_trait_name, normalize_path,
};
use crate::analysis::extract::mask::mask_comments_and_strings;
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasArgList},
};
use std::path::{Path, PathBuf};

/// The two renderings of `type_name`'s `Display` for one call: the template
/// and, for each `{}` placeholder in order, the closed reading of the field it
/// prints on both versions of the constructor.
#[derive(Clone, Debug)]
pub(super) struct DisplayPin {
    template: String,
    values: Vec<ClosedChange>,
    /// The files holding what the rendering reads besides the constructor:
    /// the `Display` impl and the type's definition.
    sources: Vec<PathBuf>,
    /// The type whose `Display` this renders.
    type_name: String,
}

impl DisplayPin {
    /// The files holding the `Display` impl and the type's definition. The
    /// caller refuses when a cfg may drop any of them as a whole (a gated
    /// `mod display;` or an inner `#![cfg(..)]`): the impl read here is then
    /// not known to be the one the test's build compiles.
    pub(super) fn sources(&self) -> &[PathBuf] {
        &self.sources
    }

    /// The type whose `Display` this renders.
    pub(super) fn type_name(&self) -> &str {
        &self.type_name
    }

    /// Whether the diff leaves the `Display` impl and the type definition as
    /// they were: in each file holding either, the diff changes no line but
    /// the constructor's one (`owner_file`, whose sole replaced line is one
    /// added and one removed line), so the old rendering is read from the
    /// same template, argument order and field types as the new one. Over-
    /// refuses on any other change to those files; `None` counts (not
    /// computed) refuse.
    pub(super) fn sources_unchanged(
        &self,
        owner_file: &Path,
        counts: Option<&ChangedLineCounts>,
    ) -> bool {
        let Some(counts) = counts else {
            return false;
        };
        // The constructor's own file must be seen with its one replaced line
        // before an absent file is trusted to read as unchanged: a path that
        // does not key the counts (`(0, 0)`) refuses here.
        counts.counts(owner_file) == (1, 1)
            && self.sources.iter().all(|file| {
                let expected = if normalize_path(file) == normalize_path(owner_file) {
                    (1, 1)
                } else {
                    (0, 0)
                };
                counts.counts(file) == expected
            })
    }

    /// Whether `expected` (a string literal) equals exactly one of the two
    /// renderings of the built value `call` (the lowered `name(1, 2, 3)`)
    /// and the renderings differ: the assertion passes on one version of the
    /// constructor and fails on the other. Every printed field must evaluate
    /// for the call's literal arguments; `false` is "no evidence".
    pub(super) fn pins_rendering(&self, name: &str, call: &str, expected: &str) -> bool {
        let Some(expected) = string_contents(expected) else {
            return false;
        };
        let (mut before, mut after) = (Vec::new(), Vec::new());
        for value in &self.values {
            let Some((old, new)) = value.plain_values(name, call) else {
                return false;
            };
            before.push(old);
            after.push(new);
        }
        let (before, after) = (
            render(&self.template, &before),
            render(&self.template, &after),
        );
        before != after && (expected == before || expected == after)
    }
}

/// Macros a file that keeps the standard `to_string` may invoke, by bare
/// name: none of them declares an item or an import.
const PLAIN_MACROS: &[&str] = &[
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "format",
    "format_args",
    "write",
    "writeln",
    "print",
    "println",
    "eprint",
    "eprintln",
    "vec",
    "matches",
    "panic",
    "unreachable",
    "todo",
    "unimplemented",
    "dbg",
    "concat",
    "stringify",
    "line",
    "column",
    "file",
    "cfg",
];

/// Built-in attributes that run no macro, by bare name. `derive` and
/// `cfg_attr` are read separately.
const PLAIN_ATTRIBUTES: &[&str] = &[
    "test",
    "cfg",
    "ignore",
    "should_panic",
    "allow",
    "warn",
    "deny",
    "forbid",
    "expect",
    "doc",
    "inline",
    "must_use",
    "non_exhaustive",
    "repr",
    "cold",
    "track_caller",
    "deprecated",
];

/// The standard derives; any other name may be a procedural macro.
const PLAIN_DERIVES: &[&str] = &[
    "Debug",
    "Clone",
    "Copy",
    "PartialEq",
    "Eq",
    "PartialOrd",
    "Ord",
    "Hash",
    "Default",
];

/// Tokens that, inside a macro's arguments, may declare or import an item.
const ITEM_KEYWORDS: &[&str] = &[
    "use",
    "trait",
    "impl",
    "mod",
    "extern",
    "macro_rules",
    "macro",
];

/// Whether `value.to_string()` in `test_file`, on a value of `type_name`,
/// is the standard `ToString` over `Display`. A trait in scope with a
/// by-value `to_string(self)` and a blanket impl (`impl<T> Ext for T`) wins
/// method resolution over `ToString::to_string(&self)`, and no impl names
/// the type. A trait is in scope only through the prelude, an import or a
/// declaration of the file the call sits in (an inline `mod tests` reaches
/// its own file's items through `use super::*`), so this reads that one
/// file with the parser and admits only what cannot bring such a trait in.
/// Everything else refuses:
///
/// - the file is not indexed, was read by the lexical fallback or does not
///   parse cleanly;
/// - an import that is not rooted at a sysroot crate (`std`/`core`/`alloc`,
///   with no dependency key of the file's package taking that name), unless
///   it imports exactly `type_name` (no rename, no group `self`) or is the
///   `use super::*` of an inline module; more than one import of
///   `type_name`, or any `<path>::type_name` outside an import, also refuses
///   (the bare name must be the one thing the test calls);
/// - a `trait`, `extern crate`, `macro_rules!` or `macro` item;
/// - a macro invoked by path or by a name outside [`PLAIN_MACROS`], at item
///   or expression position or inside another macro's arguments, and any
///   item keyword inside macro arguments;
/// - an attribute outside [`PLAIN_ATTRIBUTES`], a `derive` outside
///   [`PLAIN_DERIVES`], and every `cfg_attr`.
///
/// Known limit, shared with every assertion reader: a crate-wide
/// `#[macro_use] extern crate` in another file that shadows one of the
/// admitted macro or attribute names.
pub(super) fn file_keeps_standard_to_string(
    index: &RustIndex,
    test_file: &Path,
    type_name: &str,
) -> bool {
    let Some(facts) = index
        .files()
        .get(test_file)
        .filter(|facts| !facts.used_lexical_fallback)
    else {
        return false;
    };
    let Some(parse) = parse_clean_source_file(&facts.source) else {
        return false;
    };
    let declared = &index
        .member_crates
        .foreign_dependency_names(test_file)
        .declared;
    let sysroot =
        |segment: &str| matches!(segment, "std" | "core" | "alloc") && !declared.contains(segment);
    let root = parse.tree();
    let mut type_imports = 0usize;
    let mut import_ranges = Vec::new();
    for node in root.syntax().descendants() {
        if ast::Trait::can_cast(node.kind())
            || ast::ExternCrate::can_cast(node.kind())
            || ast::MacroRules::can_cast(node.kind())
            || ast::MacroDef::can_cast(node.kind())
        {
            return false;
        }
        if let Some(import) = ast::Use::cast(node.clone()) {
            let inline = node
                .ancestors()
                .filter_map(ast::Module::cast)
                .any(|module| module.item_list().is_some());
            let Some(tree) = import.use_tree() else {
                return false;
            };
            let Some(count) = plain_import(&tree, "", inline, type_name, &sysroot) else {
                return false;
            };
            type_imports += count;
            import_ranges.push(node.text_range());
        } else if let Some(call) = ast::MacroCall::cast(node.clone()) {
            if !plain_macro_call(&call) {
                return false;
            }
        } else if let Some(attribute) = ast::Attr::cast(node.clone()) {
            if !plain_attribute(&attribute.syntax().text().to_string()) {
                return false;
            }
        }
    }
    // The bare type name is the only spelling of the type outside imports:
    // a `c::Version::new(..)` beside an imported `Version` could name two
    // different items.
    let qualified = root
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.text() == type_name)
        .filter(|token| {
            !import_ranges
                .iter()
                .any(|range| range.contains_range(token.text_range()))
        })
        .any(|token| previous_token(&token).is_some_and(|before| before.text() == "::"));
    type_imports <= 1 && !qualified
}

/// The token before `token`, skipping whitespace and comments.
fn previous_token(token: &ra_ap_syntax::SyntaxToken) -> Option<ra_ap_syntax::SyntaxToken> {
    std::iter::successors(token.prev_token(), |token| token.prev_token())
        .find(|token| !token.kind().is_trivia())
}

/// How many times the import tree binds `type_name`, when every leaf is one
/// [`file_keeps_standard_to_string`] admits; `None` refuses. `prefix` is the
/// enclosing groups' path, `inline` whether the `use` sits in an inline
/// module.
fn plain_import(
    tree: &ast::UseTree,
    prefix: &str,
    inline: bool,
    type_name: &str,
    sysroot: &impl Fn(&str) -> bool,
) -> Option<usize> {
    let own = tree
        .path()
        .map(|path| path.syntax().text().to_string())
        .unwrap_or_default();
    if own.contains(|c: char| !(c.is_alphanumeric() || c == '_' || c == ':')) {
        // Whitespace, a comment, a raw identifier or generic arguments.
        return None;
    }
    let path = match (prefix.is_empty(), own.is_empty()) {
        (true, _) => own,
        (false, true) => prefix.to_string(),
        (false, false) => format!("{prefix}::{own}"),
    };
    if let Some(list) = tree.use_tree_list() {
        if tree.rename().is_some() || tree.star_token().is_some() {
            return None;
        }
        return list
            .use_trees()
            .map(|child| plain_import(&child, &path, inline, type_name, sysroot))
            .sum();
    }
    // A leading `::` names the extern prelude, the same crate the bare first
    // segment names in a file `declared` speaks for.
    let segments = path
        .strip_prefix("::")
        .unwrap_or(&path)
        .split("::")
        .collect::<Vec<_>>();
    let (Some(first), Some(last)) = (segments.first(), segments.last()) else {
        return None;
    };
    if first.is_empty() || segments.iter().any(|segment| segment.is_empty()) {
        return None;
    }
    if sysroot(first) {
        // Nothing the standard library exports takes `to_string` over; a
        // rename or a glob of it is as plain.
        return Some(0);
    }
    if tree.rename().is_some() {
        return None;
    }
    if tree.star_token().is_some() {
        return (inline && path == "super").then_some(0);
    }
    (*last == type_name).then_some(1)
}

/// Whether the macro call is one of [`PLAIN_MACROS`] by bare name and its
/// arguments invoke only such macros and spell no item keyword.
fn plain_macro_call(call: &ast::MacroCall) -> bool {
    let named = call
        .path()
        .is_some_and(|path| PLAIN_MACROS.contains(&path.syntax().text().to_string().as_str()));
    named
        && call.token_tree().is_none_or(|tokens| {
            tokens
                .syntax()
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
                .filter(|token| !token.kind().is_trivia())
                .all(|token| {
                    let text = token.text();
                    if ITEM_KEYWORDS.contains(&text) {
                        return false;
                    }
                    if text != "!" {
                        return true;
                    }
                    // `name!` inside the arguments: a nested invocation.
                    match previous_token(&token) {
                        Some(name)
                            if name.text().chars().all(is_ident) && !name.text().is_empty() =>
                        {
                            PLAIN_MACROS.contains(&name.text())
                                && previous_token(&name).is_none_or(|before| before.text() != "::")
                        }
                        _ => true,
                    }
                })
        })
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Whether the attribute's text is a built-in attribute that runs no macro.
fn plain_attribute(text: &str) -> bool {
    let compact = text
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>();
    let Some(inner) = compact
        .strip_prefix("#![")
        .or_else(|| compact.strip_prefix("#["))
        .and_then(|rest| rest.strip_suffix(']'))
    else {
        return false;
    };
    let name = inner.split(|c: char| !is_ident(c)).next().unwrap_or("");
    let rest = inner.strip_prefix(name).unwrap_or(inner);
    if rest.starts_with(':') {
        // A path: a tool or procedural attribute.
        return false;
    }
    if name == "derive" {
        return rest
            .strip_prefix('(')
            .and_then(|list| list.strip_suffix(')'))
            .is_some_and(|list| {
                list.split(',')
                    .filter(|item| !item.is_empty())
                    .all(|item| PLAIN_DERIVES.contains(&item))
            });
    }
    PLAIN_ATTRIBUTES.contains(&name)
}

/// `template` with each `{}` replaced by the next value's decimal and `{{` /
/// `}}` read as braces. The template is one [`plain_placeholders`] accepted.
fn render(template: &str, values: &[i128]) -> String {
    let mut out = String::new();
    let mut values = values.iter();
    let mut chars = template.chars().peekable();
    while let Some(ch) = chars.next() {
        match (ch, chars.peek().copied()) {
            ('{', Some('{')) | ('}', Some('}')) => {
                chars.next();
                out.push(ch);
            }
            ('{', Some('}')) => {
                chars.next();
                if let Some(value) = values.next() {
                    out.push_str(&value.to_string());
                }
            }
            _ => out.push(ch),
        }
    }
    out
}

/// The renderer of `type_name`'s one standard `Display` impl, when it prints
/// only integer fields, unconditionally and by value, including `field`, the
/// changed one (read as `change`). `owner_body` is the constructor, whose
/// unchanged initializers give the other printed fields; `field_type` is a
/// field's declared type.
pub(super) fn display_pin(
    type_name: &str,
    field: &str,
    change: &ClosedChange,
    owner_body: &str,
    owner_name: &str,
    field_type: impl Fn(&str) -> Option<String>,
    index: &RustIndex,
) -> Option<DisplayPin> {
    if field.starts_with("r#") {
        return None;
    }
    let mut formatters = index.functions().iter().filter(|function| {
        function.name == "fmt"
            && impl_trait_name(&function.id.0).as_deref() == Some("Display")
            && impl_self_type_name(&function.id.0).as_deref() == Some(type_name)
    });
    let (Some(fmt), None) = (formatters.next(), formatters.next()) else {
        return None;
    };
    if !(fmt_is_standard_display(fmt, type_name, index)
        && display_dispatch_is_unambiguous(index, fmt)
        && !workspace_declares_trait(index, "Display"))
    {
        return None;
    }
    let (template, printed) = body_template(&fmt.body)?;
    if !printed.iter().any(|printed| printed == field) {
        return None;
    }
    let values = printed
        .iter()
        .map(|printed| {
            let ty = field_type(printed).filter(|ty| INTEGER_TYPES.contains(&ty.as_str()))?;
            if printed == field {
                Some(change.clone())
            } else {
                ClosedChange::read_unchanged_field(owner_body, owner_name, printed, &ty)
            }
        })
        .collect::<Option<Vec<_>>>()?;
    let mut sources = vec![fmt.file.clone()];
    for (path, facts) in index.files().iter() {
        if facts.source.contains(type_name)
            && declares_type(&mask_comments_and_strings(&facts.source), type_name)
        {
            sources.push(path.clone());
        }
    }
    Some(DisplayPin {
        template,
        values,
        sources,
        type_name: type_name.to_string(),
    })
}

/// The impl is `impl Display for T` or `impl fmt::Display for T` of the
/// standard library, in a parser-backed file, and is not cfg-gated.
fn fmt_is_standard_display(fmt: &FunctionSummary, type_name: &str, index: &RustIndex) -> bool {
    let FunctionContainer::TraitImpl {
        trait_path,
        self_ty,
    } = &fmt.item.container
    else {
        return false;
    };
    let Some(facts) = index
        .files()
        .get(&fmt.file)
        .filter(|facts| !facts.used_lexical_fallback)
    else {
        return false;
    };
    let path_ok = match trait_path.trim() {
        "std::fmt::Display" | "core::fmt::Display" => true,
        "fmt::Display" => !declaring_file_rebinds(&facts.source, "fmt", false, index),
        "Display" => !declaring_file_rebinds(&facts.source, "Display", false, index),
        _ => false,
    };
    path_ok
        && self_ty.trim() == type_name
        && fmt.item.has_body
        && fmt.item.has_self_param
        && indexed_item_nesting(index, &fmt.file, &fmt.name, fmt.start_line, true)
            .is_some_and(|nesting| !nesting.cfg_gated)
}

/// `fn fmt(&self, f: ..) -> .. { write!(f, "<template>", ..) }` whose `{}`
/// placeholders each take an argument spelled `self.<field>` (or
/// `&self.<field>`): the template's text and the fields in placeholder order.
fn body_template(body: &str) -> Option<(String, Vec<String>)> {
    let parse = parse_clean_source_file(body)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let block = function.body()?;
    let list = block.stmt_list()?;
    if list.statements().next().is_some() {
        return None;
    }
    let Some(ast::Expr::MacroExpr(tail)) = list.tail_expr() else {
        return None;
    };
    let call = tail.macro_call()?;
    if call
        .path()
        .is_none_or(|path| path.syntax().text() != "write")
    {
        return None;
    }
    let tokens = call.token_tree()?;
    let text = tokens.syntax().text().to_string();
    let inner = text
        .trim()
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))?;
    let formatter = function
        .param_list()
        .and_then(|params| params.params().next())
        .and_then(|param| param.pat())
        .map(|pat| pat.syntax().text().to_string())?;
    let arguments = macro_arguments(inner)?;
    let [first, template, values @ ..] = arguments.as_slice() else {
        return None;
    };
    let placeholders = plain_placeholders(template)?;
    if first.trim() != formatter || placeholders != values.len() {
        return None;
    }
    let fields = values
        .iter()
        .map(|value| {
            let value = value.trim();
            let field = value
                .strip_prefix('&')
                .map_or(value, str::trim_start)
                .strip_prefix("self.")?;
            (is_plain_identifier(field)).then(|| field.to_string())
        })
        .collect::<Option<Vec<_>>>()?;
    Some((template.trim().trim_matches('"').to_string(), fields))
}

fn is_plain_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The comma-separated arguments of a macro call, each as source text. A
/// named argument (`name = value`) refuses.
fn macro_arguments(inner: &str) -> Option<Vec<String>> {
    let parse = parse_clean_source_file(&format!("fn ripr_args() {{ ripr({inner}); }}"))?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let mut statements = function.body()?.stmt_list()?.statements();
    let (Some(ast::Stmt::ExprStmt(statement)), None) = (statements.next(), statements.next())
    else {
        return None;
    };
    let ast::Expr::CallExpr(call) = statement.expr()? else {
        return None;
    };
    call.arg_list()?
        .args()
        .map(|argument| {
            let named = matches!(
                &argument,
                ast::Expr::BinExpr(binary)
                    if matches!(binary.op_kind(), Some(ast::BinaryOp::Assignment { .. }))
            );
            (!named).then(|| argument.syntax().text().to_string())
        })
        .collect()
}

/// The number of `{}` placeholders of a plain string-literal template whose
/// only braces are `{}` and the escapes `{{` and `}}`; anything else (a
/// flag, name, position or inline capture) is `None`.
fn plain_placeholders(template: &str) -> Option<usize> {
    let literal = template.trim();
    if !literal.starts_with('"') || !literal.ends_with('"') || literal.len() < 2 {
        return None;
    }
    let inner = &literal[1..literal.len() - 1];
    if inner.contains(['"', '\\']) {
        return None;
    }
    let mut count = 0;
    let mut chars = inner.chars().peekable();
    while let Some(ch) = chars.next() {
        match (ch, chars.peek().copied()) {
            ('{', Some('{')) | ('}', Some('}')) => {
                chars.next();
            }
            ('{', Some('}')) => {
                chars.next();
                count += 1;
            }
            ('{' | '}', _) => return None,
            _ => {}
        }
    }
    Some(count)
}
