//! Formatting dispatch (RIPR-SPEC-0297) as reach of a changed `Display::fmt` / `Debug::fmt`.
//!
//! A test never spells `fmt`: `format!("{:?}", err)`, `err.to_string()` and
//! `write!(out, "{}", err)` run the owner's `fmt` through the formatting
//! machinery. Name-based call matching therefore never relates such a test to
//! a changed `impl Display for T` / `impl Debug for T`.
//!
//! This module recognises that dispatch conservatively. It admits a test only
//! when every link is established from syntax alone:
//!
//! - the owner is `fmt` of a `Display` or `Debug` impl for `T` (generic
//!   arguments of the self type are ignored, as `impl_self_type_name` does);
//! - exactly one indexed `fmt` carries that trait and self type, and exactly
//!   one `struct`/`enum`/`union`/`type` named `T` is declared in the index (a
//!   same-named type elsewhere, possibly with a derived `Debug`, fails closed);
//! - a formatting macro (or `.to_string()` for `Display`, when no inherent
//!   `to_string` exists for `T`) not rebound by `macro_rules!`/`use` has a
//!   placeholder whose trait matches (`{}` vs `{:?}`), with every positional
//!   argument accounted for by the format string, and
//! - the placeholder's argument is built as `T` (struct literal, tuple
//!   struct, enum variant) directly or by a preceding `let`, or is one bare
//!   call of a test-side helper declared to return `T` (`helper_value`;
//!   reach only, never the pinned-output route).
//!
//! An argument of unknown type, a mismatched trait, a width/precision
//! argument (`$`, `*`) or an unrelated type admits nothing. Derived `Debug`
//! has no indexed `fmt` owner and is out of scope.

mod helper_value;

use super::{
    impl_self_type_name, impl_trait_name, initializer_is_one_head_expr, is_ident_byte,
    is_variant_name, last_let_statement, type_head,
};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::rust_index::{FunctionSummary, RustIndex, TestSummary};
use crate::analysis::sync_memo::SyncMemo;
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum FmtTrait {
    Display,
    Debug,
}

/// Macros that format their arguments with `{}` / `{:?}` placeholders, and the
/// index of the format-string argument.
const FORMAT_MACROS: &[(&str, usize)] = &[
    ("format", 0),
    ("format_args", 0),
    ("print", 0),
    ("println", 0),
    ("eprint", 0),
    ("eprintln", 0),
    ("write", 1),
    ("writeln", 1),
];

/// Trait and self type of a `Display`/`Debug` `fmt` owner.
fn fmt_owner(owner: &FunctionSummary) -> Option<(FmtTrait, String)> {
    if owner.name != "fmt" {
        return None;
    }
    let fmt_trait = match impl_trait_name(&owner.id.0)?.as_str() {
        "Display" => FmtTrait::Display,
        "Debug" => FmtTrait::Debug,
        _ => return None,
    };
    Some((fmt_trait, impl_self_type_name(&owner.id.0)?))
}

/// Whether `owner` is a `Display`/`Debug` `fmt` whose reach this module judges.
pub(super) fn is_fmt_dispatch_owner(owner: &FunctionSummary) -> bool {
    fmt_owner(owner).is_some()
}

/// Display owner identity shared by pin admission and its fallback refusal.
pub(in crate::analysis) fn is_display_fmt_owner(owner: &FunctionSummary) -> bool {
    matches!(fmt_owner(owner), Some((FmtTrait::Display, _)))
}

/// #18826: whether `fmt`, a `Display::fmt` owner, is the one formatter a
/// `{}` placeholder of its self type runs: the type is
/// declared exactly once, no inherent `to_string` competes with `Display`, and
/// no `macro_rules!` or non-std `use` rebinds `write!`.
pub(in crate::analysis) fn display_dispatch_is_unambiguous(
    index: &RustIndex,
    fmt: &FunctionSummary,
) -> bool {
    is_display_fmt_owner(fmt)
        && FmtContext::new(index, fmt).is_some_and(|context| {
            context.type_declared_once
                && !context.competing_to_string
                && !context.shadowed_macros.contains(&"write")
        })
}

/// Cheap lexical prefilter for the candidate index: the body may format.
pub(super) fn body_may_dispatch_fmt(body: &str) -> bool {
    ["format", "write", "print", "to_string"]
        .iter()
        .any(|needle| body.contains(needle))
}

/// Facts about the owner's type and the workspace that hold for every test
/// of one owner, computed once per owner and probe instead of per test.
#[derive(Debug)]
pub(super) struct FmtContext {
    /// Exactly one type named like the owner's self type is declared.
    type_declared_once: bool,
    /// Some indexed function named `to_string` belongs to an impl of the
    /// self type: an inherent `to_string` would win over `Display`.
    competing_to_string: bool,
    /// Formatting macros a `macro_rules!` or non-std `use` can rebind.
    shadowed_macros: Vec<&'static str>,
    /// Inherent associated fns of the self type whose only indexed
    /// declaration returns `Self` or the type: `T::name(..)` builds a `T`.
    constructors: Vec<String>,
    /// Test-side helpers declared to return the self type, read on the first
    /// test that asks; the pin and production routes never do.
    helpers: std::sync::OnceLock<helper_value::Candidates>,
}

impl FmtContext {
    pub(super) fn new(index: &RustIndex, owner: &FunctionSummary) -> Option<Self> {
        let (_, self_type) = fmt_owner(owner)?;
        let competing_to_string = index.functions().iter().any(|function| {
            function.name == "to_string"
                && impl_self_type_name(&function.id.0).as_deref() == Some(self_type.as_str())
        });
        let mut declared = 0usize;
        let mut shadowed_macros = Vec::new();
        for file in index.files().values() {
            let source: &str = &file.source;
            let names_type = source.contains(self_type.as_str());
            let names_macro = source.contains("macro_rules") || source.contains("use");
            if !names_type && !names_macro {
                continue;
            }
            let masked = mask_comments_and_strings(source);
            if names_type {
                declared += declarations_in(&masked, &self_type);
            }
            if names_macro {
                for &(name, _) in FORMAT_MACROS {
                    if !shadowed_macros.contains(&name) && rebinds_macro(&masked, name) {
                        shadowed_macros.push(name);
                    }
                }
            }
        }
        Some(Self {
            type_declared_once: declared == 1,
            competing_to_string,
            shadowed_macros,
            constructors: super::inherent_constructor_names(index, &self_type),
            helpers: std::sync::OnceLock::new(),
        })
    }
}

/// Run-scoped memo of [`FmtContext`] by owner slot. The context depends only
/// on `(index, owner)`, so every probe of one owner shares one build instead
/// of re-masking the workspace per probe. Bound to the first index it serves:
/// an owner outside that index, or a query against another index, builds
/// fresh and is never cached, so a key can only name the same context.
#[derive(Clone, Debug, Default)]
pub(in crate::analysis) struct FmtContextMemo {
    index_identity: SyncMemo<Option<(usize, usize, u64)>>,
    by_owner_slot: SyncMemo<BTreeMap<usize, Arc<Option<FmtContext>>>>,
    /// `FmtContext::new` runs through this memo, so a test can tell a hit
    /// from a rebuild.
    #[cfg(test)]
    builds: SyncMemo<usize>,
}

impl FmtContextMemo {
    pub(super) fn context(
        &self,
        index: &RustIndex,
        owner: &FunctionSummary,
    ) -> Arc<Option<FmtContext>> {
        let Some(slot) = self.slot_key(index, owner) else {
            return Arc::new(self.build(index, owner));
        };
        if let Some(cached) = self.by_owner_slot.borrow().get(&slot) {
            return Arc::clone(cached);
        }
        // Built outside the lock: other owners keep reading while the
        // workspace is masked. A concurrent duplicate build is identical.
        let built = Arc::new(self.build(index, owner));
        Arc::clone(self.by_owner_slot.borrow_mut().entry(slot).or_insert(built))
    }

    fn build(&self, index: &RustIndex, owner: &FunctionSummary) -> Option<FmtContext> {
        #[cfg(test)]
        {
            *self.builds.borrow_mut() += 1;
        }
        FmtContext::new(index, owner)
    }

    #[cfg(test)]
    pub(super) fn builds_for_test(&self) -> usize {
        *self.builds.borrow()
    }

    fn slot_key(&self, index: &RustIndex, owner: &FunctionSummary) -> Option<usize> {
        let identity = index.storage_identity();
        {
            let mut guard = self.index_identity.borrow_mut();
            match *guard {
                None => *guard = Some(identity),
                Some(bound_identity) if bound_identity != identity => return None,
                Some(_) => {}
            }
        }
        index.function_slot(owner)
    }
}

/// Whether masked source defines `macro_rules! name` or imports `name` from
/// a non-std/core path (`use mylog::println;`).
fn rebinds_macro(masked: &str, name: &str) -> bool {
    if !masked.contains(name) {
        return false;
    }
    let mut previous = "";
    for token in masked
        .split(|c: char| !(crate::analysis::is_name_letter(c) || c == '_'))
        .filter(|token| !token.is_empty())
    {
        if token == name && previous == "macro_rules" {
            return true;
        }
        previous = token;
    }
    masked.split(';').any(|statement| {
        let Some(at) = statement
            .match_indices("use")
            .map(|(at, _)| at)
            .find(|&at| {
                // The keyword as a whole word. What follows it need not be a
                // space: `use` then a newline, a tab, `::` or `{` imports too.
                !statement[..at]
                    .bytes()
                    .next_back()
                    .is_some_and(is_ident_byte)
                    && !statement[at + "use".len()..]
                        .bytes()
                        .next()
                        .is_some_and(is_ident_byte)
                    // `use<'a, T>` is a precise-capture bound, not an import.
                    && !statement[at + "use".len()..].trim_start().starts_with('<')
            })
        else {
            return false;
        };
        let path = &statement[at + "use".len()..];
        let names = imports_leaf(path, name);
        let root = path.trim_start().split("::").next().unwrap_or("").trim();
        names && !matches!(root, "std" | "core" | "alloc")
    })
}

/// Whether a `use` path binds `name` as a leaf: the name is not followed by
/// `::` (`use chrono::format::X;` binds `X`, not `format`), or it is the
/// target of `as` (`use m::log as format;`).
fn imports_leaf(path: &str, name: &str) -> bool {
    let bytes = path.as_bytes();
    let mut search = 0usize;
    while let Some(at) = path[search..].find(name).map(|at| search + at) {
        search = at + name.len();
        let end = at + name.len();
        let whole = (at == 0 || !is_ident_byte(bytes[at - 1]))
            && bytes.get(end).is_none_or(|byte| !is_ident_byte(*byte));
        if !whole {
            continue;
        }
        let followed_by_path = path[end..].trim_start().starts_with("::");
        if !followed_by_path {
            return true;
        }
    }
    false
}

/// Whether `test` formats a value of the owner's self type through the
/// owner's trait. `same_name_ids` are the indexed functions named like the
/// owner; more than one `fmt` for the owner's trait and self type is
/// ambiguous and fails closed.
pub(super) fn test_dispatches_to_fmt(
    test: &TestSummary,
    owner: &FunctionSummary,
    same_name_ids: &[&str],
    context: &FmtContext,
) -> bool {
    body_dispatches_to_fmt(&test.body, owner, same_name_ids, context, &[])
}

/// [`test_dispatches_to_fmt`] that also types a value built by a test-side
/// helper (#5334). Only for a change **below** `fmt`, where `owner` is the
/// `fmt` caller of the changed function: the typing shows that `fmt` runs,
/// not which of its branches do, so a change inside `fmt` never asks.
pub(super) fn test_dispatches_to_fmt_with_helpers(
    test: &TestSummary,
    owner: &FunctionSummary,
    same_name_ids: &[&str],
    context: &FmtContext,
    index: &RustIndex,
) -> bool {
    let helpers = fmt_owner(owner).map_or_else(Vec::new, |(_, self_type)| {
        context
            .helpers
            .get_or_init(|| helper_value::Candidates::new(index, owner, &self_type))
            .admitted_for(index, test)
    });
    body_dispatches_to_fmt(&test.body, owner, same_name_ids, context, &helpers)
}

/// [`test_dispatches_to_fmt`] over any function body: the body formats a
/// value of the owner's self type through the owner's trait.
fn body_dispatches_to_fmt(
    body: &str,
    owner: &FunctionSummary,
    same_name_ids: &[&str],
    context: &FmtContext,
    helpers: &[&str],
) -> bool {
    let Some((fmt_trait, self_type)) = fmt_owner(owner) else {
        return false;
    };
    if !context.type_declared_once || !body_may_dispatch_fmt(body) {
        return false;
    }
    let same_fmt_impls = same_name_ids
        .iter()
        .filter(|id| {
            impl_self_type_name(id).as_deref() == Some(self_type.as_str())
                && impl_trait_name(id).and_then(|name| trait_of(&name)) == Some(fmt_trait)
        })
        .count();
    if same_fmt_impls != 1 {
        return false;
    }
    // Only code the test can run formats anything: a `to_string()` in a
    // literal `if false` block, a never-called closure or nested fn, or after
    // a `return` reaches nothing.
    // Typing evidence still reads the whole body: a dead closure that
    // captures a receiver (`let f = move || e;`) is a use that makes `e`
    // uncertain whether or not `f` ever runs.
    let live = super::fmt_live::live_body(body);
    let scan = mask_comments_and_strings(&live);
    let masked = mask_comments_and_strings(body);
    (fmt_trait == FmtTrait::Display
        && !context.competing_to_string
        && to_string_dispatch(&scan, &masked, &self_type, &context.constructors, helpers))
        || macro_dispatch(
            body, &scan, &masked, fmt_trait, &self_type, context, helpers,
        )
}

/// #18342: the one production function in the owner's own file that formats
/// a value of the owner's self type through the owner's trait, such as
/// heck's `fn to_kebab_case(&self) { AsKebabCase(self).to_string() }` for
/// `impl Display for AsKebabCase { fn fmt }`. Nothing spells `fmt`, so the
/// name-based helper chain stops there; this is the reach edge above it.
///
/// Fail-closed: the same typing rules as a test's dispatch (one declaration
/// of the type, one `fmt` for the trait and type, a constructor literal or
/// typed `let` receiver, matching placeholders, no inherent `to_string`, no
/// rebound macro, live code only); a caller body that declares or imports
/// anything (`struct`, `enum`, `union`, `type`, `use`, `as`), which could
/// rebind the type's name, is not read; and more than one such function, or
/// one outside the owner's file, yields none.
pub(super) fn production_dispatch_caller<'i>(
    index: &'i RustIndex,
    owner: &FunctionSummary,
) -> Option<&'i FunctionSummary> {
    fmt_owner(owner)?;
    let context = FmtContext::new(index, owner)?;
    let same_name_ids: Vec<&str> = index
        .functions()
        .iter()
        .filter(|function| function.name == owner.name)
        .map(|function| function.id.0.as_str())
        .collect();
    let mut callers = index.functions().iter().filter(|function| {
        function.file == owner.file
            && function.id != owner.id
            && function.item.has_body
            && !function.source_role.is_evidence_role()
            && !body_may_rebind_names(&function.body)
            && body_dispatches_to_fmt(&function.body, owner, &same_name_ids, &context, &[])
    });
    let caller = callers.next()?;
    callers.next().is_none().then_some(caller)
}

/// Whether a function body holds an item or import that could rebind a name
/// or hide uncalled code: `struct`, `enum`, `union`, `type`, `use`, an `as`
/// rename, an `impl`/`trait`/`mod` item, or a nested `fn` item (a second `fn`
/// word after the body's own leading `fn`), read as whole words of the masked
/// body. A nested `fn` body runs only when called, so formatting inside it is
/// not formatting by the outer function.
fn body_may_rebind_names(body: &str) -> bool {
    let masked = mask_comments_and_strings(body);
    let mut fn_words = 0usize;
    masked
        .split(|c: char| !(crate::analysis::is_name_letter(c) || c == '_'))
        .any(|token| {
            if token == "fn" {
                fn_words += 1;
                return fn_words > 1;
            }
            matches!(
                token,
                "struct" | "enum" | "union" | "type" | "use" | "as" | "impl" | "trait" | "mod"
            )
        })
}

/// `value.to_string()` where `value` is typed as `self_type` by the strict
/// rule below (constructor literal or typed `let`).
fn to_string_dispatch(
    scan: &str,
    masked: &str,
    self_type: &str,
    constructors: &[String],
    helpers: &[&str],
) -> bool {
    let mut search = 0usize;
    while let Some(at) = scan[search..].find(".to_string").map(|at| search + at) {
        search = at + 1;
        if to_string_dispatch_at(masked, at, self_type, constructors, helpers) {
            return true;
        }
    }
    false
}

/// The `.to_string` at `at` is a call whose receiver is typed `self_type`.
fn to_string_dispatch_at(
    masked: &str,
    at: usize,
    self_type: &str,
    constructors: &[String],
    helpers: &[&str],
) -> bool {
    let after = masked[at + ".to_string".len()..].trim_start();
    if !after.starts_with("()") {
        return false;
    }
    let receiver = receiver_before(masked, at);
    let lets = lets_before(masked, at);
    expr_has_type(
        receiver,
        Scope {
            lets: &lets,
            body: masked,
            constructors,
            helpers,
        },
        self_type,
    )
}

/// Whether one fixed output fragment of an ordinary format template changed.
/// The original lexical admission stays the withholding ceiling for placeholder,
/// argument and cancelling-fragment edits. Token validation prevents quotes in
/// raw strings, characters or comments from hiding them, and also admits a real
/// fixed-fragment edit the lexical scanner mis-parsed (a `'"'` argument).
pub(in crate::analysis) fn changes_only_string_literals(
    before: Option<&str>,
    after: Option<&str>,
) -> bool {
    let (Some(before), Some(after)) = (before, after) else {
        return false;
    };
    let (Some(outside_before), Some(outside_after)) =
        (outside_strings(before), outside_strings(after))
    else {
        return false;
    };
    if before == after || outside_before != outside_after {
        return false;
    }
    let (Some((kept_before, template_before)), Some((kept_after, template_after))) =
        (format_template(before), format_template(after))
    else {
        return false;
    };
    let (Some((groups_before, text_before)), Some((groups_after, text_after))) = (
        format_fragments(&template_before),
        format_fragments(&template_after),
    ) else {
        return false;
    };
    if kept_before != kept_after
        || groups_before != groups_after
        || text_before.len() != text_after.len()
    {
        return false;
    }
    // Exactly one fixed fragment differs by written source. A change confined
    // to line-continuation bytes rides the fragment it joins, so it counts as a
    // spelling-only edit of that fragment.
    text_before
        .iter()
        .zip(&text_after)
        .filter(|(a, b)| a != b)
        .count()
        == 1
}

/// Original literal-only lexical boundary, retained as an admission ceiling.
fn outside_strings(text: &str) -> Option<String> {
    let mut kept = String::new();
    let mut in_string = false;
    let mut escaped = false;
    for c in text.chars() {
        if in_string {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
                kept.push('"');
            }
        } else {
            kept.push(c);
            in_string = c == '"';
        }
    }
    (!in_string).then_some(kept)
}

/// Decode the first ordinary string token (the eligible tail's template) into
/// characters paired with their source spelling, validating every string
/// literal and preserving all other source bytes. In particular, argument-string
/// edits are not a fixed-output witness: precision can suppress their change.
/// Raw strings stay outside this bounded reading.
fn format_template(text: &str) -> Option<(String, Vec<(char, String)>)> {
    use ra_ap_syntax::{
        AstNode,
        ast::{self, AstToken, IsString},
    };
    let parsed = crate::analysis::syntax::parse_clean_source_file(&format!(
        "fn ripr_format_edit() {{ {text}; }}"
    ))?;
    let mut kept = String::new();
    let mut template = None;
    for element in parsed.tree().syntax().descendants_with_tokens() {
        let Some(token) = element.into_token() else {
            continue;
        };
        if let Some(string) = ast::String::cast(token.clone()) {
            // Token-tree literals need explicit escape validation even when
            // the outer macro parses cleanly. Reject suffixes and raw forms.
            if !token.text().starts_with('"') || !token.text().ends_with('"') {
                return None;
            }
            let value = string.value().ok()?;
            if template.is_none() {
                let text = token.text();
                let mut chars: Vec<(char, String)> = Vec::new();
                let mut valid = true;
                let mut at = None;
                string.escaped_char_ranges(&mut |range, decoded| {
                    let (start, end) = (usize::from(range.start()), usize::from(range.end()));
                    let (Ok(c), Some(source)) = (decoded, text.get(start..end)) else {
                        valid = false;
                        return;
                    };
                    // Skipped bytes (a line continuation) stay with the enclosing
                    // item; a leading one has no item to join and fails closed.
                    let previous = at.unwrap_or(1);
                    if previous < start {
                        match (chars.last_mut(), text.get(previous..start)) {
                            (Some(last), Some(gap)) => last.1.push_str(gap),
                            _ => valid = false,
                        }
                    }
                    at = Some(end);
                    chars.push((c, source.to_owned()));
                });
                if let (Some(end), Some(close)) = (at, text.len().checked_sub(1))
                    && end < close
                    && let (Some(last), Some(gap)) = (chars.last_mut(), text.get(end..close))
                {
                    last.1.push_str(gap);
                }
                let decoded: String = chars.iter().map(|(c, _)| *c).collect();
                if !valid || decoded != value {
                    return None;
                }
                template = Some(chars);
                kept.push_str("\"\"");
                continue;
            }
        }
        kept.push_str(token.text());
    }
    Some((kept, template?))
}

/// Ordered groups and fixed fragments as source spellings, with doubled braces
/// reading as literal braces. A group or fragment is compared by the source it
/// is written in, so re-spelling a placeholder (`{}` as `\u{7b}\u{7d}`) is an
/// edit to the group while re-spelling a fixed character is an edit to its
/// fragment. Comparing one changed fragment avoids cancellation across
/// placeholders (e.g. `1{}` to `{}1` for the value 1). This does not interpret
/// the full Rust format-specifier grammar.
fn format_fragments(template: &[(char, String)]) -> Option<(Vec<String>, Vec<String>)> {
    let mut groups = Vec::new();
    let mut fragments = Vec::new();
    let mut fragment = String::new();
    let mut at = 0;
    while at < template.len() {
        let (c, source) = (&template[at].0, &template[at].1);
        at += 1;
        match c {
            '{' if template.get(at).map(|next| next.0) == Some('{') => {
                fragment.push_str(source);
                fragment.push_str(&template[at].1);
                at += 1;
            }
            '{' => {
                fragments.push(std::mem::take(&mut fragment));
                let mut group = source.clone();
                let mut spec = false;
                loop {
                    let (next, next_source) = template.get(at)?;
                    at += 1;
                    if *next == '{' {
                        return None;
                    }
                    group.push_str(next_source);
                    if *next == ':' && !spec {
                        spec = true;
                        // a fill character may be a brace: `{:{<3}` is one group
                        if let (Some(fill), Some(align)) = (template.get(at), template.get(at + 1))
                            && matches!(align.0, '<' | '^' | '>')
                        {
                            group.push_str(&fill.1);
                            group.push_str(&align.1);
                            at += 2;
                        }
                        continue;
                    }
                    if *next == '}' {
                        break;
                    }
                }
                groups.push(group);
            }
            '}' if template.get(at).map(|next| next.0) == Some('}') => {
                fragment.push_str(source);
                fragment.push_str(&template[at].1);
                at += 1;
            }
            '}' => return None,
            _ => fragment.push_str(source),
        }
    }
    fragments.push(fragment);
    Some((groups, fragments))
}

/// RIPR-SPEC-0297: `assert_eq!(value.to_string(), "literal")` pins the whole
/// text a `Display::fmt` writes when `value` is typed as the owner's self
/// type and the test reaches that `fmt` by dispatch. One side is a string
/// literal and the other a `.to_string()` call or, #21721, a whole `format!`
/// whose placeholders carry no flags, either of them also through one plain
/// `let`; every other shape (a computed expected string, a `Debug` owner) is
/// not read. A receiver typed only by a test helper's return is not read
/// either: that route is reach only.
pub(in crate::analysis) fn assertion_pins_display_string(
    test: &TestSummary,
    assertion: &crate::analysis::facts::OracleFact,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    let Some((FmtTrait::Display, self_type)) = fmt_owner(owner) else {
        return false;
    };
    if !matches!(
        assertion.kind,
        crate::domain::OracleKind::ExactValue | crate::domain::OracleKind::WholeObjectEquality
    ) || !assertion.text.trim_start().starts_with("assert_eq!")
    {
        return false;
    }
    let same_name_ids: Vec<&str> = index
        .functions()
        .iter()
        .filter(|function| function.name == owner.name)
        .map(|function| function.id.0.as_str())
        .collect();
    let Some(context) = FmtContext::new(index, owner) else {
        return false;
    };
    if context.competing_to_string
        || !body_dispatches_to_fmt(&test.body, owner, &same_name_ids, &context, &[])
    {
        return false;
    }
    let sides = super::super::propagation_witness::compared_sides(&assertion.text);
    let [first, second] = sides.as_slice() else {
        return false;
    };
    // One string token: `"a".to_owned() + "b"` starts and ends with a quote
    // but is a computed expectation.
    let is_literal = |side: &str| {
        let side = side.trim();
        let Some(inner) = side
            .strip_prefix('"')
            .and_then(|rest| rest.strip_suffix('"'))
        else {
            return false;
        };
        let mut escaped = false;
        inner.chars().all(|c| {
            let ok = escaped || c != '"';
            escaped = !escaped && c == '\\';
            ok
        })
    };
    let value = match (is_literal(first), is_literal(second)) {
        (false, true) => first,
        (true, false) => second,
        _ => return false,
    };
    let masked = mask_comments_and_strings(&test.body);
    let bound = value
        .trim()
        .bytes()
        .all(is_ident_byte)
        .then(|| bound_text(&test.body, &masked, value.trim()))
        .flatten();
    let value = bound.unwrap_or(value.trim());
    // The assertion's own span: a side repeated elsewhere in the test is
    // ambiguous, so it fails closed.
    if test.body.matches(value).count() != 1 {
        return false;
    }
    let Some(side_start) = test.body.find(value) else {
        return false;
    };
    let side = side_start..side_start + value.len();
    if let Some(tail) = value.strip_suffix(".to_string()") {
        // The `.to_string` offset inside the masked body.
        let at = side_start + tail.len();
        return masked
            .get(at..)
            .is_some_and(|rest| rest.starts_with(".to_string"))
            && to_string_dispatch_at(&masked, at, &self_type, &context.constructors, &[]);
    }
    let (Some(raw_side), Some(masked_side)) =
        (test.body.get(side.clone()), masked.get(side.clone()))
    else {
        return false;
    };
    if !is_whole_plain_format(raw_side, masked_side) {
        return false;
    }
    // Only this side is searched for the macro; the typing evidence still
    // reads the whole body.
    let only_the_side = [
        " ".repeat(side.start),
        masked_side.to_string(),
        " ".repeat(masked.len().saturating_sub(side.end)),
    ]
    .concat();
    macro_dispatch(
        &test.body,
        &only_the_side,
        &masked,
        FmtTrait::Display,
        &self_type,
        &context,
        &[],
    )
}

/// The initializer of the test's one plain `let name = ..;`. A `mut`, typed
/// or repeated binding is not read.
fn bound_text<'a>(body: &'a str, masked: &str, name: &str) -> Option<&'a str> {
    let binding = format!("let {name} = ");
    let mut found = masked.match_indices(&binding);
    let (at, _) = found.next()?;
    let words = |text: &str| {
        text.split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .filter(|word| *word == name)
            .count()
    };
    // The binding and the assertion are the only two uses.
    if found.next().is_some() || words(masked) != 2 {
        return None;
    }
    let start = at + binding.len();
    let end = start + super::super::reveal::twin_statement(masked.get(start..)?).len();
    Some(body.get(start..end)?.trim())
}

/// `side` is one `format!(..)` with no macro in its arguments, which could
/// print the value and keep only its length, and nothing else; and no placeholder of its
/// template has flags, which could cut or pad the changed text away.
fn is_whole_plain_format(side: &str, masked: &str) -> bool {
    let Some(open) = masked
        .strip_prefix("format!")
        .filter(|rest| rest.starts_with('('))
        .map(|rest| masked.len() - rest.len())
    else {
        return false;
    };
    if masked.matches('!').count() != 1
        || matching_close(masked.as_bytes(), open) != Some(masked.len() - 1)
    {
        return false;
    }
    let arguments = split_top_level(masked, side, open + 1, masked.len() - 1);
    arguments
        .first()
        .and_then(|(_, template)| string_literal_content(template))
        .is_some_and(|template| {
            let fixed = template.replace("{{", "").replace("}}", "");
            fixed.split('{').skip(1).all(|hole| {
                hole.split('}')
                    .next()
                    .is_some_and(|hole| !hole.contains(':'))
            })
        })
}

/// The receiver expression ending at `dot`: an identifier or a bracketed
/// constructor (`Site::new(..)`, `Site { .. }`, `(expr)`), else empty.
fn receiver_before(masked: &str, dot: usize) -> &str {
    let bytes = masked.as_bytes();
    let mut start = dot;
    if matches!(bytes.get(dot.wrapping_sub(1)), Some(b')' | b'}')) {
        let (open_byte, close_byte) = if bytes[dot - 1] == b')' {
            (b'(', b')')
        } else {
            (b'{', b'}')
        };
        let mut depth = 0usize;
        let mut open = None;
        for index in (0..dot).rev() {
            if bytes[index] == close_byte {
                depth += 1;
            } else if bytes[index] == open_byte {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    open = Some(index);
                    break;
                }
            }
        }
        let Some(mut open) = open else { return "" };
        while open > 0 && bytes[open - 1].is_ascii_whitespace() && open_byte == b'{' {
            open -= 1;
        }
        start = open;
    }
    while start > 0 && (is_ident_byte(bytes[start - 1]) || bytes[start - 1] == b':') {
        start -= 1;
    }
    // A field access or method-chain tail (`other.err.to_string()`) is not
    // the bare binding it spells.
    if masked[..start].trim_end().ends_with('.') {
        return "";
    }
    masked.get(start..dot).unwrap_or("")
}

/// Count of `struct`/`enum`/`union`/`type` declarations of `name`.
fn declarations_in(masked: &str, name: &str) -> usize {
    let mut previous = "";
    let mut count = 0usize;
    for token in masked
        .split(|c: char| !(crate::analysis::is_name_letter(c) || c == '_'))
        .filter(|token| !token.is_empty())
    {
        if token == name && matches!(previous, "struct" | "enum" | "union" | "type") {
            count += 1;
        }
        previous = token;
    }
    count
}

fn trait_of(name: &str) -> Option<FmtTrait> {
    match name {
        "Display" => Some(FmtTrait::Display),
        "Debug" => Some(FmtTrait::Debug),
        _ => None,
    }
}

/// `scan` is the live-code view of the masked body (dead regions blanked):
/// only a macro call found there reaches. `masked` is the full masked body:
/// the typing evidence (lets, escapes, captures) is read from all of it, so
/// blanking dead code never removes a use that makes a receiver uncertain.
fn macro_dispatch(
    raw: &str,
    scan: &str,
    masked: &str,
    fmt_trait: FmtTrait,
    self_type: &str,
    context: &FmtContext,
    helpers: &[&str],
) -> bool {
    if raw.len() != masked.len() || scan.len() != masked.len() {
        return false;
    }
    let bytes = scan.as_bytes();
    let mut search = 0usize;
    while let Some(bang) = scan[search..].find('!').map(|at| search + at) {
        search = bang + 1;
        let name_start = scan[..bang]
            .bytes()
            .rposition(|byte| !is_ident_byte(byte))
            .map_or(0, |at| at + 1);
        let name = scan.get(name_start..bang).unwrap_or("");
        let Some(&(_, format_index)) = FORMAT_MACROS.iter().find(|(known, _)| *known == name)
        else {
            continue;
        };
        if context.shadowed_macros.contains(&name) {
            continue;
        }
        // A path-qualified macro is the std one only through `std::`/`core::`.
        let qualifier = scan.get(..name_start).unwrap_or("");
        if qualifier.ends_with("::") && !std_rooted(qualifier) {
            continue;
        }
        let after = scan[bang + 1..].trim_start();
        let open = scan.len() - after.len();
        if bytes.get(open) != Some(&b'(') {
            continue;
        }
        let Some(close) = matching_close(bytes, open) else {
            continue;
        };
        let args = split_top_level(masked, raw, open + 1, close);
        let lets = lets_before(masked, name_start);
        let scope = Scope {
            lets: &lets,
            body: masked,
            constructors: &context.constructors,
            helpers,
        };
        if args_dispatch(&args, format_index, scope, fmt_trait, self_type) {
            return true;
        }
    }
    false
}

/// Whether the path `qualifier` (ending in `::`) is exactly `std::` or
/// `core::`, rooted at the start of the path (optionally `::std::`), not a
/// segment of a longer path (`mystd::`, `foo::std::`).
fn std_rooted(qualifier: &str) -> bool {
    let Some(path) = qualifier.strip_suffix("::") else {
        return false;
    };
    let segment_start = path
        .bytes()
        .rposition(|byte| !is_ident_byte(byte))
        .map_or(0, |at| at + 1);
    if !matches!(&path[segment_start..], "std" | "core") {
        return false;
    }
    let before = path[..segment_start].trim_end();
    match before.strip_suffix("::") {
        Some(rest) => !rest
            .trim_end()
            .bytes()
            .next_back()
            .is_some_and(is_ident_byte),
        None => !before
            .bytes()
            .next_back()
            .is_some_and(|byte| is_ident_byte(byte) || byte == b':'),
    }
}

/// `(masked, raw)` text of one macro argument.
type Arg<'a> = (&'a str, &'a str);

fn args_dispatch(
    args: &[Arg<'_>],
    format_index: usize,
    scope: Scope<'_>,
    fmt_trait: FmtTrait,
    self_type: &str,
) -> bool {
    let Some((_, format_raw)) = args.get(format_index) else {
        return false;
    };
    let Some(format) = string_literal_content(format_raw) else {
        return false;
    };
    let Some(placeholders) = placeholders(format, !scope.helpers.is_empty()) else {
        return false;
    };
    let mut positional: Vec<&str> = Vec::new();
    let mut named: Vec<(&str, &str)> = Vec::new();
    for (masked, _) in &args[format_index + 1..] {
        match masked.split_once('=') {
            Some((name, value))
                if !value.starts_with('=')
                    && !name.is_empty()
                    && name.trim().bytes().all(is_ident_byte) =>
            {
                named.push((name.trim(), value.trim()));
            }
            _ => positional.push(masked.trim()),
        }
    }
    // Resolve every placeholder first. The placeholders must account for
    // each positional argument exactly (a turbofish or closure comma splits
    // one argument into several and shifts the rest), and every named
    // argument must be used; otherwise nothing is credited.
    let mut next = 0usize;
    let mut used = vec![false; positional.len()];
    let mut used_named: Vec<&str> = Vec::new();
    let mut resolved: Vec<(Option<FmtTrait>, &str)> = Vec::new();
    for placeholder in &placeholders {
        let expr = match &placeholder.arg {
            PlaceholderArg::Next => {
                let at = next;
                next += 1;
                match positional.get(at) {
                    Some(expr) => {
                        used[at] = true;
                        *expr
                    }
                    None => return false,
                }
            }
            PlaceholderArg::Index(at) => match positional.get(*at) {
                Some(expr) => {
                    used[*at] = true;
                    *expr
                }
                None => return false,
            },
            PlaceholderArg::Name(name) => {
                match named.iter().find(|(candidate, _)| candidate == name) {
                    Some((_, value)) => {
                        used_named.push(name);
                        *value
                    }
                    None => *name,
                }
            }
        };
        resolved.push((placeholder.fmt_trait, expr));
    }
    if used.iter().any(|used| !used) || named.iter().any(|(name, _)| !used_named.contains(name)) {
        return false;
    }
    resolved.iter().any(|(placeholder_trait, expr)| {
        *placeholder_trait == Some(fmt_trait) && expr_has_type(expr, scope, self_type)
    })
}

enum PlaceholderArg<'a> {
    Next,
    Index(usize),
    Name(&'a str),
}

struct Placeholder<'a> {
    arg: PlaceholderArg<'a>,
    /// `None` for `{:x}`, `{:p}` and the like: a different trait.
    fmt_trait: Option<FmtTrait>,
}

/// Placeholders of a format string, or `None` when the string uses width or
/// precision arguments (`$`, `*`) that shift argument positions.
fn placeholders(format: &str, read_fill: bool) -> Option<Vec<Placeholder<'_>>> {
    let bytes = format.as_bytes();
    let mut found = Vec::new();
    let mut at = 0usize;
    while at < bytes.len() {
        match bytes[at] {
            b'{' if bytes.get(at + 1) == Some(&b'{') => at += 2,
            b'{' => {
                let end = at + 1 + format[at + 1..].find('}')?;
                let inner = &format[at + 1..end];
                // A nested brace is a dynamic spec (`{0:{width}}`): fail closed.
                if inner.contains('{') {
                    return None;
                }
                let (arg, spec) = inner.split_once(':').unwrap_or((inner, ""));
                // A character before an alignment marker is the fill, not a
                // count: `{:*^20}` takes no argument for its `*`. Read only
                // on the helper-value route, so no other relation moves.
                let mut chars = spec.chars();
                let counts = match (chars.next(), chars.next()) {
                    (Some(_), Some('<' | '^' | '>')) if read_fill => chars.as_str(),
                    _ => spec,
                };
                if counts.contains('$') || counts.contains('*') {
                    return None;
                }
                let arg = arg.trim();
                let arg = if arg.is_empty() {
                    PlaceholderArg::Next
                } else if arg.bytes().all(|byte| byte.is_ascii_digit()) {
                    PlaceholderArg::Index(arg.parse().ok()?)
                } else if arg.bytes().all(is_ident_byte) {
                    PlaceholderArg::Name(arg)
                } else {
                    return None;
                };
                let fmt_trait = if spec.ends_with('?') {
                    Some(FmtTrait::Debug)
                } else if spec.ends_with(['x', 'X', 'o', 'b', 'e', 'E', 'p']) {
                    None
                } else {
                    Some(FmtTrait::Display)
                };
                found.push(Placeholder { arg, fmt_trait });
                at = end + 1;
            }
            _ => at += 1,
        }
    }
    Some(found)
}

/// Content of a plain `"..."` literal; raw and byte strings are not read.
fn string_literal_content(raw: &str) -> Option<&str> {
    let raw = raw.trim();
    raw.strip_prefix('"')?.strip_suffix('"')
}

/// Whether the argument expression is a value of `self_type`, from syntax
/// that constructs `Self` itself: the bare type name, a struct literal,
/// tuple struct or enum variant, or a `let` binding initialized so (or
/// annotated `: self_type`) before the macro. Associated consts and factory
/// functions (`T::LABEL`, `T::make()`) may have another type and are refused,
/// unless the index shows `make` is the type's only inherent associated fn of
/// that name and its declared return is exactly `Self` or the type.
fn expr_has_type(expr: &str, scope: Scope<'_>, self_type: &str) -> bool {
    let mut expr = expr.trim();
    loop {
        let stripped = expr
            .strip_prefix('&')
            .or_else(|| expr.strip_prefix("mut "))
            .map(str::trim_start);
        match stripped {
            Some(next) => expr = next,
            None => break,
        }
    }
    if expr.is_empty() {
        return false;
    }
    if expr.bytes().all(is_ident_byte) {
        return expr == self_type || binding_has_type(scope, expr, self_type);
    }
    initializer_is_one_head_expr(expr)
        && (constructs_self(expr, self_type, scope.constructors)
            || helper_call(expr, scope.helpers))
}

/// Whether `expr` is exactly one bare call `name(..)` of an admitted helper:
/// no path, turbofish or method chain, and nothing after the call.
fn helper_call(expr: &str, helpers: &[&str]) -> bool {
    let end = expr
        .bytes()
        .position(|byte| !is_ident_byte(byte))
        .unwrap_or(expr.len());
    let (name, rest) = expr.split_at(end);
    let arguments = rest.trim_start();
    helpers.contains(&name)
        && arguments.starts_with('(')
        && matching_close(arguments.as_bytes(), 0) == Some(arguments.len() - 1)
}

fn constructs_self(expr: &str, self_type: &str, constructors: &[String]) -> bool {
    let Some((segments, next)) = type_head(expr) else {
        return false;
    };
    let opens = matches!(next, Some(b'(' | b'{'));
    match segments.as_slice() {
        // `Site(..)` / `crate::Site { .. }`: only an in-crate prefix may
        // precede the type, so `Error::Site(..)` (a variant named like the
        // type) and `other_crate::Site { .. }` (a foreign type sharing the
        // name) are not a `Site`.
        [prefix @ .., last] if opens && *last == self_type && in_crate_prefix(prefix) => true,
        [prefix @ .., ty, name] => {
            *ty == self_type
                && in_crate_prefix(prefix)
                && (is_variant_name(name) || (opens && constructors.iter().any(|c| c == name)))
        }
        _ => false,
    }
}

/// Whether a path prefix keeps naming the local type: empty, or only
/// `crate`, `self` or `super` (the rule `binding_has_type` applies to
/// annotations).
fn in_crate_prefix(prefix: &[&str]) -> bool {
    prefix
        .iter()
        .all(|segment| matches!(*segment, "crate" | "self" | "super"))
}

/// What a macro argument can be typed from: the statements finished before
/// the macro (`lets`) and the whole masked test body (`body`).
#[derive(Clone, Copy)]
struct Scope<'a> {
    lets: &'a str,
    body: &'a str,
    constructors: &'a [String],
    /// Test-side helpers this test calls that are declared to return the
    /// self type ([`helper_value`]).
    helpers: &'a [&'a str],
}

/// Whether the occurrence of `binding` at `at` is the callee of the whole
/// initializer of its own `let`: `let [mut] version = version(..);`.
fn is_own_initializer_callee(body: &str, at: usize, binding: &str) -> bool {
    let Some(head) = body[..at]
        .trim_end()
        .strip_suffix('=')
        .and_then(|head| head.trim_end().strip_suffix(binding))
    else {
        return false;
    };
    if !head.ends_with(|c: char| c.is_whitespace()) {
        return false;
    }
    let head = head.trim_end();
    let own_let = head
        .strip_suffix("let")
        .or_else(|| {
            head.strip_suffix("mut")
                .and_then(|head| head.trim_end().strip_suffix("let"))
        })
        .is_some_and(|prefix| !prefix.bytes().next_back().is_some_and(is_ident_byte));
    let arguments = body[at + binding.len()..].trim_start();
    own_let
        && arguments.starts_with('(')
        && matching_close(arguments.as_bytes(), 0)
            .is_some_and(|close| arguments[close + 1..].trim_start().starts_with(';'))
}

/// Whether `binding` is confined to the shapes that keep its type known:
/// every whole-word occurrence in the masked test body is either the single
/// typed `let [mut] binding`, an argument of a formatting macro, or the
/// receiver of `.to_string()`, or the callee of that `let`'s own initializer
/// when it names an admitted helper. Any other occurrence (a pattern, closure or
/// `fn` parameter, struct shorthand, match arm, another expression) may bind
/// or move the name, so it stays untyped. This is a closed list of allowed
/// shapes rather than an enumeration of binders.
fn binding_confined(body: &str, binding: &str, helpers: &[&str]) -> bool {
    let bytes = body.as_bytes();
    let ranges = format_macro_ranges(body);
    let mut typed_lets = 0usize;
    let mut search = 0usize;
    while let Some(at) = body[search..].find(binding).map(|at| search + at) {
        search = at + binding.len();
        let after = at + binding.len();
        let whole = (at == 0 || !is_ident_byte(bytes[at - 1]))
            && bytes.get(after).is_none_or(|byte| !is_ident_byte(*byte));
        if !whole {
            continue;
        }
        let before = body[..at].trim_end();
        let in_macro = ranges
            .iter()
            .any(|&(start, end)| start <= at && at < end && plain_arguments(&body[start..end]));
        let to_string_receiver = body[after..]
            .trim_start()
            .strip_prefix(".to_string")
            .is_some_and(|rest| rest.trim_start().starts_with('('));
        let typed_let = before
            .strip_suffix("let")
            .or_else(|| before.strip_suffix("let mut"))
            .is_some_and(|prefix| !prefix.bytes().next_back().is_some_and(is_ident_byte));
        if typed_let {
            typed_lets += 1;
        } else if !(in_macro
            || to_string_receiver
            || helpers.contains(&binding) && is_own_initializer_callee(body, at, binding))
        {
            return false;
        }
    }
    typed_lets == 1
}

/// Macro arguments that are plain expressions: no blocks, closures or
/// patterns (`{`, `|`, `=>`, `match`, `if`, `let`), where a name could be
/// bound rather than used. A nested macro's own arguments are judged on their
/// own range, so a binder in an enclosing macro's block never counts.
fn plain_arguments(arguments: &str) -> bool {
    !arguments.contains(['{', '|'])
        && !arguments.contains("=>")
        && !arguments
            .split(|c: char| !(crate::analysis::is_name_letter(c) || c == '_'))
            .any(|token| matches!(token, "match" | "if" | "let"))
}

/// Byte ranges of the arguments of every standard formatting macro call.
fn format_macro_ranges(masked: &str) -> Vec<(usize, usize)> {
    let bytes = masked.as_bytes();
    let mut ranges = Vec::new();
    let mut search = 0usize;
    while let Some(bang) = masked[search..].find('!').map(|at| search + at) {
        search = bang + 1;
        let name_start = masked[..bang]
            .bytes()
            .rposition(|byte| !is_ident_byte(byte))
            .map_or(0, |at| at + 1);
        let name = masked.get(name_start..bang).unwrap_or("");
        if !FORMAT_MACROS.iter().any(|(known, _)| *known == name) {
            continue;
        }
        let open = masked.len() - masked[bang + 1..].trim_start().len();
        if bytes.get(open) != Some(&b'(') {
            continue;
        }
        if let Some(close) = matching_close(bytes, open) {
            ranges.push((open + 1, close));
        }
    }
    ranges
}

fn binding_has_type(scope: Scope<'_>, binding: &str, self_type: &str) -> bool {
    let lets = scope.lets;
    if !binding_confined(scope.body, binding, scope.helpers) {
        return false;
    }
    let Some(statement) = last_let_statement(lets, binding) else {
        return false;
    };
    let Some(eq) = statement.find('=') else {
        return false;
    };
    let pattern = &statement[..eq];
    if let Some(colon) = pattern.find(':') {
        // A path-qualified annotation (`other_crate::Merge`) may name a type
        // of another crate or module that merely shares the local type's
        // name; only an in-crate prefix keeps the annotation the local type.
        return type_head(&pattern[colon + 1..]).is_some_and(|(segments, _)| {
            segments.last() == Some(&self_type) && in_crate_prefix(&segments[..segments.len() - 1])
        });
    }
    let init = statement[eq + 1..].trim();
    let value = init
        .trim_start_matches(['&'])
        .trim_start()
        .trim_start_matches("mut ");
    initializer_is_one_head_expr(init)
        && (constructs_self(value, self_type, scope.constructors)
            || helper_call(value.trim_end(), scope.helpers))
}

/// Statements finished (`;`) before `at`: the only `let`s that can type an
/// argument of a macro at `at`.
fn lets_before(masked: &str, at: usize) -> String {
    let before = &masked[..at];
    before
        .rfind(';')
        .map_or(String::new(), |end| before[..=end].to_string())
}

fn matching_close(bytes: &[u8], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, byte) in bytes.get(open..)?.iter().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return (*byte == b')').then_some(open + offset);
                }
            }
            _ => {}
        }
    }
    None
}

/// Split `masked[start..end]` at top-level commas, pairing each piece with the
/// same byte range of `raw` (masking preserves length).
fn split_top_level<'a>(masked: &'a str, raw: &'a str, start: usize, end: usize) -> Vec<Arg<'a>> {
    let mut args = Vec::new();
    let mut depth = 0usize;
    let mut piece = start;
    for (offset, byte) in masked.as_bytes()[start..end].iter().enumerate() {
        let at = start + offset;
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                args.push((&masked[piece..at], raw.get(piece..at).unwrap_or("")));
                piece = at + 1;
            }
            _ => {}
        }
    }
    let tail = raw.get(piece..end).unwrap_or("");
    if !tail.trim().is_empty() {
        args.push((&masked[piece..end], tail));
    }
    args
}

#[cfg(test)]
mod tests;
