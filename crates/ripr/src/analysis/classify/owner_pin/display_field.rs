//! A field printed by its type's `Display` impl (#18826).
//!
//! `assert_eq!(format!("{}", Version::new(1, 2, 3)), "1.2.3")` observes the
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
//! ([`DisplayPin::sources`]). The `.to_string()` spelling is not read at
//! all (`display_rendered_call`): method resolution may pick a `to_string`
//! other than `ToString`'s, which this analysis cannot rule out.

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
use crate::analysis::classify::reveal::{file_use_statements, use_statement_first_segment};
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
}

impl DisplayPin {
    /// The files holding the `Display` impl and the type's definition. The
    /// caller refuses when a cfg may drop any of them as a whole (a gated
    /// `mod display;` or an inner `#![cfg(..)]`): the impl read here is then
    /// not known to be the one the test's build compiles.
    pub(super) fn sources(&self) -> &[PathBuf] {
        &self.sources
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
    if write_may_be_rebound_unseen(fmt, index) {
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
                ClosedChange::read_unchanged_field(owner_body, owner_name, printed, &ty, field)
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
    })
}

/// Whether `write!` in the formatter's file may be a macro the rebinding scan
/// of `display_dispatch_is_unambiguous` does not see: that scan reads
/// `macro_rules!` items and imports that name `write`. A `#[macro_use]`
/// anywhere in the workspace can bring one in with no such name, and so can a
/// macro that writes a `macro_rules!` under a name it is handed
/// (`macro_rules! $name`). A glob import from outside the crate and the
/// standard library is refused here as well; the related-test glob checks
/// already refuse the shapes found so far, and this keeps the rule local.
fn write_may_be_rebound_unseen(fmt: &FunctionSummary, index: &RustIndex) -> bool {
    let outside_glob = index.files().get(&fmt.file).is_none_or(|facts| {
        file_use_statements(&facts.source).iter().any(|statement| {
            statement.contains('*')
                && !matches!(
                    use_statement_first_segment(statement),
                    Some("crate" | "self" | "super" | "std" | "core" | "alloc")
                )
        })
    });
    outside_glob
        || index.files().values().any(|facts| {
            facts.source.contains("macro_use")
                // A nightly `macro write(..)` item needs this feature gate.
                || facts.source.contains("decl_macro")
                || defines_a_macro_under_an_unread_name(&facts.source)
        })
}

/// Whether the text holds a `macro_rules` whose defined name is not a plain
/// identifier right after the `!`: a metavariable, a raw identifier, a comment, or anything
/// else this reading cannot name. Raw text on purpose, so a mention in a
/// comment refuses too.
fn defines_a_macro_under_an_unread_name(source: &str) -> bool {
    source.match_indices("macro_rules").any(|(at, word)| {
        let rest = source[at + word.len()..].trim_start();
        // Anything but `!` right after the word is unread as well: a comment
        // there (`macro_rules /* c */ ! r#write`) still defines the macro.
        let Some(name) = rest.strip_prefix('!') else {
            return true;
        };
        let name = name.trim_start();
        // `r#write` defines `write` too, under a spelling the scan skips.
        name.starts_with("r#")
            || !name.starts_with(|first: char| first.is_alphabetic() || first == '_')
    })
}

/// The impl is `impl Display for T` or `impl fmt::Display for T` of the
/// standard library, in a parser-backed file, and is not cfg-gated.
fn fmt_is_standard_display(fmt: &FunctionSummary, type_name: &str, index: &RustIndex) -> bool {
    let FunctionContainer::TraitImpl {
        trait_path,
        self_ty,
        impl_generics: _,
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
        .is_some_and(|first| first.is_alphabetic() || first == '_')
        && chars.all(|c| crate::analysis::is_name_letter(c) || c == '_')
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
