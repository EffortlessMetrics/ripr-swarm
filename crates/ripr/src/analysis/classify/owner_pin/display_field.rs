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
//! call may resolve to something other than the standard `ToString`
//! ([`DisplayPin::to_string_rebound`]).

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
    /// `.to_string()` may run something other than the standard `ToString`
    /// ([`to_string_may_be_rebound`]); the `format!("{}", ..)` spelling
    /// names `Display` itself and does not read this.
    to_string_rebound: bool,
}

impl DisplayPin {
    /// The files holding the `Display` impl and the type's definition. The
    /// caller refuses when a cfg may drop any of them as a whole (a gated
    /// `mod display;` or an inner `#![cfg(..)]`): the impl read here is then
    /// not known to be the one the test's build compiles.
    pub(super) fn sources(&self) -> &[PathBuf] {
        &self.sources
    }

    /// Whether a `.to_string()` rendering may not be the `Display` one.
    pub(super) fn to_string_rebound(&self) -> bool {
        self.to_string_rebound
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

/// Whether a `value.to_string()` somewhere in the workspace may run something
/// other than the standard `ToString` over `Display`. A trait in scope with a
/// by-value `to_string(self)` and a blanket impl (`impl<T> Ext for T`) wins
/// method resolution over `ToString::to_string(&self)`, and no impl names the
/// type. Which traits a test has in scope is not resolved here, so the read
/// is of the whole workspace, token-based (not line-based) and over-refuses.
/// It answers `true` when any indexed file:
///
/// - names `to_string` other than as a method call `.to_string(` (a
///   declaration, a path, a macro argument that may become a declaration);
/// - has a `use` or `extern crate`, at any depth or visibility, whose first
///   segment is not `crate`/`self`/`super`, a workspace package, or a sysroot
///   crate (`std`/`core`/`alloc`) no dependency key of the file's package
///   takes: an outside crate may bring such a trait into scope, directly or
///   through a re-export;
/// - invokes a macro through a path that starts anywhere else, or carries an
///   attribute that spells a `::` path (an outside derive or attribute macro)
///   or a `path = ..` (a module file the index may not hold), or uses
///   `include!`.
///
/// Known limits: an identifier a macro assembles from pieces, and an outside
/// macro reached with no path (`#[macro_use]` needs the `extern crate` this
/// refuses, so that leaves a workspace macro forwarding to one).
fn to_string_may_be_rebound(index: &RustIndex) -> bool {
    index.files().iter().any(|(path, facts)| {
        let declared = &index.member_crates.foreign_dependency_names(path).declared;
        let own = |segment: &str| {
            matches!(segment, "crate" | "self" | "super")
                || (matches!(segment, "std" | "core" | "alloc") && !declared.contains(segment))
                || index
                    .package_names
                    .iter()
                    .any(|name| name == segment || name.replace('-', "_") == segment)
        };
        let masked = mask_comments_and_strings(&facts.source);
        names_to_string_outside_a_call(&masked)
            || file_use_statements(&facts.source).iter().any(|statement| {
                use_statement_first_segment(statement).is_none_or(|segment| !own(segment))
            })
            || names_outside_crate(&masked, "extern crate", &own)
            || masked.contains("include!")
            || outside_macro_path(&masked, &own)
            || attribute_reaches_outside(&masked)
    })
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Whether masked source names `to_string` anywhere but in `.to_string(`.
fn names_to_string_outside_a_call(masked: &str) -> bool {
    masked.match_indices("to_string").any(|(at, name)| {
        let (before, after) = masked.split_at(at);
        let after = after.strip_prefix(name).unwrap_or(after);
        if before.ends_with(is_ident) || after.starts_with(is_ident) {
            // Part of a longer identifier (`to_string_lossy`).
            return false;
        }
        !(before.trim_end().ends_with('.') && after.trim_start().starts_with('('))
    })
}

/// Whether the identifier after any whole-word `keyword` in masked source is
/// one `own` does not accept (`extern crate serde;`).
fn names_outside_crate(masked: &str, keyword: &str, own: &impl Fn(&str) -> bool) -> bool {
    masked.match_indices(keyword).any(|(at, word)| {
        let (before, after) = masked.split_at(at);
        let after = after.strip_prefix(word).unwrap_or(after);
        if before.ends_with(is_ident) || !after.starts_with(char::is_whitespace) {
            return false;
        }
        let name = after
            .trim_start()
            .split(|c: char| !is_ident(c))
            .next()
            .unwrap_or("");
        !own(name)
    })
}

/// Whether masked source invokes a macro through a path (`a::b::name!`)
/// whose first segment `own` does not accept.
fn outside_macro_path(masked: &str, own: &impl Fn(&str) -> bool) -> bool {
    masked.match_indices('!').any(|(at, _)| {
        let (before, after) = masked.split_at(at);
        if after.starts_with("!=") {
            return false;
        }
        let path = before
            .rsplit(|c: char| !(is_ident(c) || c == ':'))
            .next()
            .unwrap_or("");
        let path = path.trim_start_matches(':');
        path.contains("::") && !path.split("::").next().is_some_and(own)
    })
}

/// Whether any attribute of masked source spells a `::` path or a
/// `path = ..`: `#[derive(serde::Serialize)]`, `#[path = ".."] mod x;`,
/// `#[cfg_attr(unix, path = "..")]`.
fn attribute_reaches_outside(masked: &str) -> bool {
    masked.match_indices('#').any(|(at, _)| {
        let rest = masked.get(at + 1..).unwrap_or("").trim_start();
        let rest = rest.strip_prefix('!').map_or(rest, str::trim_start);
        if !rest.starts_with('[') {
            return false;
        }
        let mut depth = 0usize;
        let mut end = rest.len();
        for (index, c) in rest.char_indices() {
            match c {
                '[' => depth += 1,
                ']' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        end = index;
                        break;
                    }
                }
                _ => {}
            }
        }
        let attribute = rest.get(..end).unwrap_or(rest);
        attribute.contains("::")
            || attribute.match_indices("path").any(|(at, word)| {
                let (before, after) = attribute.split_at(at);
                let after = after.strip_prefix(word).unwrap_or(after);
                !before.ends_with(is_ident) && after.trim_start().starts_with('=')
            })
    })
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
        to_string_rebound: to_string_may_be_rebound(index),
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
