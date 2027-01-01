//! #7077: a constructed field pinned only where it equals one of its operands.
//!
//! `total_cents: subtotal + shipping` is credited by
//! `assert_eq!(q.total_cents, 9_000)`. When the same test also pins
//! `q.subtotal_cents` (initialized from `subtotal`) to `9_000`, the field
//! equals that operand for that input, so replacing the field with the
//! operand alone passes the test. Both operands must be established primitive,
//! so the dropped operator is a built-in one: a custom type can overload
//! it, and an overloaded operator may carry side effects that assertions
//! on other fields observe (#7084 review). When every test that pins the
//! field is paired this way, the exact oracle does not discriminate the
//! change.

mod primitive_binding;
use primitive_binding::TypeSite;
pub(in crate::analysis) use primitive_binding::reversed_integer_guard;
pub(super) use primitive_binding::{
    callable_context_is_closed, closed_primitive_parameters, declared_return_is_primitive,
    enum_constructor_context_is_closed, signature_leaves_primitive_name,
};

use super::super::rust_index::{RustIndex, TestSummary};
use crate::analysis::facts::{FunctionContainer, FunctionSummary};
use crate::analysis::syntax::{fn_call_has_local_binding, name_scopes_for_fn};
use crate::domain::{OracleKind, RelationReason};
use std::collections::BTreeSet;

/// Token carried in the discriminate summary when [`operand_only_pin`] holds.
pub(in crate::analysis) const FIELD_PINNED_EQUAL_TO_OPERAND: &str = "field_pinned_equal_to_operand";

/// The field whose pin cannot tell the changed initializer from one of its
/// operands, the sibling field that pins that operand, and the other operand
/// the pinning tests never vary.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::analysis) struct OperandOnlyPin {
    pub field: String,
    pub sibling: String,
    pub unseen_operand: String,
}

impl OperandOnlyPin {
    pub(in crate::analysis) fn summary(&self) -> String {
        format!(
            "Discriminator unconfirmed: every test that pins `{field}` also pins `{sibling}` to the same value ({FIELD_PINNED_EQUAL_TO_OPERAND}), so `{field}` equals that operand there and dropping `{unseen}` passes; pin `{field}` for an input where `{unseen}` changes the result",
            field = self.field,
            sibling = self.sibling,
            unseen = self.unseen_operand,
        )
    }
}

/// Whether the changed field initializer `expression` (`total_cents:
/// subtotal + shipping`) is pinned only where it equals one operand: some
/// sibling field of the same struct literal in `owner_body` is bound to that
/// operand, and every exact pin on the field in every related test sits
/// beside a pin of that sibling, on the same receiver, to the same literal.
/// Each receiver must be bound once, straight from a call to `owner_name`.
/// At least one related test must pin the field. Both operands must be
/// established primitive ([`operand_established_primitive`]): an accepted operator on
/// an operand that is not established primitive may be overloaded, and dropping an overloaded
/// operator call could skip side effects other assertions observe. Any
/// mention of the field that is not such a pin (a custom message, another
/// assertion macro, a binding read out of the result) returns `None`, as
/// does anything else ripr cannot read, which leaves the finding as it was.
pub(in crate::analysis) fn operand_only_pin(
    expression: &str,
    owner: &FunctionSummary,
    outer_imports: Option<&BTreeSet<String>>,
    tests: &[(&TestSummary, RelationReason)],
    index: &RustIndex,
) -> Option<OperandOnlyPin> {
    let (field, left, right) = binary_field_initializer(expression)?;
    let owner_name = owner.name.as_str();
    let owner_body = owner.body.as_str();
    if !primitive_binding::context_is_closed(owner, index, expression)
        || !operand_established_primitive(left, owner_body, outer_imports, index, owner, expression)
        || !operand_established_primitive(
            right,
            owner_body,
            outer_imports,
            index,
            owner,
            expression,
        )
    {
        return None;
    }
    let siblings = sibling_initializers(owner_body, expression)?;
    let mut tested = Vec::new();
    for (test, reason) in tests {
        let pins = exact_field_pins(test);
        let field_pins = pins
            .iter()
            .filter(|(_, pinned_field, _)| pinned_field == field)
            .collect::<Vec<_>>();
        let unread_mention = test.assertions.iter().any(|assertion| {
            whole_word_count(&assertion.text, field) > 0
                && !(assertion.kind == OracleKind::ExactValue
                    && exact_field_pins_of(&assertion.text)
                        .is_some_and(|(_, pinned_field, _)| pinned_field == field))
        });
        if unread_mention || whole_word_count(test.body.as_str(), field) != field_pins.len() {
            return None;
        }
        if field_pins.is_empty() {
            // A test that runs the owner and asserts without naming the field
            // may still observe it: whole-struct equality, a snapshot, or a
            // helper (`assert_quote(&q, 1_499)`), including a helper that
            // calls the owner for it (`assert_eq!(make_quote(), expected)`).
            let reaches_owner = matches!(
                reason,
                RelationReason::DirectOwnerCall | RelationReason::HelperOwnerCall
            ) || whole_word_count(test.body.as_str(), owner_name) > 0
                || test
                    .assertions
                    .iter()
                    .any(|assertion| whole_word_count(&assertion.text, owner_name) > 0);
            // With no assertion of its own it may still hand the result to a
            // helper that asserts (`check_quote(quote(2_500, 4))`).
            if reaches_owner {
                return None;
            }
            continue;
        }
        // A pin under a condition, a loop, a closure or after an early exit
        // may never run (`if false { assert_eq!(q.subtotal_cents, 9_000) }`),
        // so a pinning test with any such construct is not read.
        if has_control_flow(test.body.as_str()) {
            return None;
        }
        if field_pins.iter().any(|(receiver, _, _)| {
            !bound_once_from_owner_call(test.body.as_str(), receiver, owner_name)
        }) {
            return None;
        }
        // The same test may also observe the whole result beside its pins
        // (`assert_eq!(q, expected_quote())`, `check_quote(&q)`, a second
        // `let r = quote(..)`), or gate a pin (`#[cfg(any())]`), so every
        // statement must be a receiver binding or an assertion that reads
        // receivers only through plain fields (`assert_eq!(q.tier, Tier::Gold)`).
        let receivers = field_pins
            .iter()
            .map(|(receiver, _, _)| receiver.as_str())
            .collect::<Vec<_>>();
        let whole_result_check =
            !only_bindings_and_field_reads(test.body.as_str(), &receivers, owner_name);
        if whole_result_check {
            return None;
        }
        tested.push((
            pins.clone(),
            field_pins.into_iter().cloned().collect::<Vec<_>>(),
        ));
    }
    if tested.is_empty() {
        return None;
    }
    siblings.iter().find_map(|(sibling, operand)| {
        let unseen = if *operand == left {
            right
        } else if *operand == right {
            left
        } else {
            return None;
        };
        tested
            .iter()
            .all(|(pins, field_pins)| {
                field_pins.iter().all(|(receiver, _, value)| {
                    pins.iter()
                        .any(|(other_receiver, other_field, other_value)| {
                            other_receiver == receiver
                                && other_field == sibling
                                && other_value == value
                        })
                })
            })
            .then(|| OperandOnlyPin {
                field: field.to_string(),
                sibling: sibling.to_string(),
                unseen_operand: unseen.to_string(),
            })
    })
}

/// `name: left <op> right` with plain identifier operands and one supported
/// binary operator, regardless of whitespace around that operator.
fn binary_field_initializer(expression: &str) -> Option<(&str, &str, &str)> {
    let trimmed = expression.trim().trim_end_matches(',').trim();
    let (name, value) = trimmed.split_once(':')?;
    if value.starts_with(':') {
        return None;
    }
    let name = name.trim();
    let (left, right) = value.split_once(['+', '-', '*', '/', '%', '|', '^', '&'])?;
    let (left, right) = (left.trim(), right.trim());
    // Requiring two identifiers still refuses compound operators, additional
    // expressions, comments, paths, calls, unary operands and parentheses.
    (is_identifier(name) && is_identifier(left) && is_identifier(right) && left != right)
        .then_some((name, left, right))
}

/// Whether `operand` is established to hold a built-in-operator value, so the
/// dropped `<op>` of the initializer is a primitive operator with no call
/// to skip. A custom type can overload any accepted operator (review of
/// #7084), and an overloaded operator may carry side effects that
/// assertions on other fields observe, so an operand that cannot be established
/// primitive keeps the finding. Proof runs through the owner's own text: a
/// parameter of a primitive type, or a `let` bound to a numeric or bool
/// literal, to another established name, to an arithmetic combination of those,
/// or to an unshadowed call whose every same-named function in the index is
/// free and declares one bare primitive return. A string, char literal or
/// block comment anywhere in the owner body, or anything else unreadable,
/// proves nothing.
fn operand_established_primitive(
    operand: &str,
    owner_body: &str,
    outer_imports: Option<&BTreeSet<String>>,
    index: &RustIndex,
    owner: &FunctionSummary,
    expression: &str,
) -> bool {
    // Comments are dropped first. A string, char literal or block comment
    // could hide a binding or a type this proof would misread, so such an
    // owner is not read at all.
    let text = strip_line_comments(owner_body);
    if text.contains(['"', '\'']) || text.contains("/*") {
        return false;
    }
    let Some(direct) = primitive_binding::direct_bindings(owner, index, expression) else {
        return false;
    };
    let bindings = &direct.lets;
    let primitive_params: Vec<String> = owner_param_types(&text)
        .into_iter()
        .filter(|(name, ty)| {
            direct.parameter_is_unshadowed(name)
                && primitive_binding::type_is_primitive(ty, owner, index, TypeSite::Signature)
        })
        .map(|(name, _)| name)
        .collect();
    // A parameter that a `let` rebinds is not established up front: the
    // shadowing binding(s) must prove primitive too (review of #7084,
    // `let shipping = Money::new(shipping)` over `shipping: u64`).
    let mut established: Vec<String> = primitive_params
        .iter()
        .filter(|name| !bindings.iter().any(|binding| &binding.name == *name))
        .cloned()
        .collect();
    loop {
        let mut changed = false;
        for binding in bindings {
            let name = &binding.name;
            if established.iter().any(|seen| seen == name) {
                continue;
            }
            // Shadowing: a name is established only when every binding of it
            // proves, so the value at the literal is primitive whichever
            // binding produced it. The annotation owns the type when
            // present: a primitive annotation proves the binding outright,
            // a non-primitive one refuses it even when the initializer
            // looks like a literal (`let s: Money = 499;`).
            let all = bindings
                .iter()
                .filter(|binding| &binding.name == name)
                .all(|binding| {
                    let offset = binding.offset;
                    // A later let cannot lend its type to an earlier use.
                    let mut basis = established
                        .iter()
                        .filter(|seen| {
                            primitive_params.contains(seen) || direct.binding_precedes(seen, offset)
                        })
                        .cloned()
                        .collect::<Vec<_>>();
                    // Preserve the existing primitive-parameter rebind basis.
                    if primitive_params.contains(name) {
                        basis.push(name.clone());
                    }
                    match binding.annotation.as_deref() {
                        Some(ty) => primitive_binding::type_is_primitive(
                            ty,
                            owner,
                            index,
                            TypeSite::Annotation(offset),
                        ),
                        None => expression_established(
                            &binding.expression,
                            offset,
                            &basis,
                            &text,
                            outer_imports,
                            index,
                            owner,
                        ),
                    }
                });
            if all {
                established.push(name.clone());
                changed = true;
            }
        }
        if !changed {
            return established.iter().any(|seen| seen == operand);
        }
    }
}

/// Whether one binding initializer proves its name primitive. A typed
/// binding with a primitive annotation proves it outright; the value forms
/// are read by [`expression_established`].
fn expression_established(
    expr: &str,
    offset: usize,
    established: &[String],
    owner_body: &str,
    outer_imports: Option<&BTreeSet<String>>,
    index: &RustIndex,
    owner: &FunctionSummary,
) -> bool {
    let expr = expr.trim();
    if is_identifier(expr) {
        return expr == "true" || expr == "false" || established.iter().any(|name| name == expr);
    }
    if let Some(callee) = call_callee(expr) {
        return call_established_primitive(callee, offset, owner_body, outer_imports, index);
    }
    arithmetic_established(expr, established, owner, index, offset)
}

struct CallCallee<'a> {
    name: &'a str,
    qualified: bool,
}

/// The last segment and qualification of a plain free call (`name(..)`, `a::b::name(..)`),
/// when the whole expression is exactly that call. A method call, a
/// turbofish, a chained transform or a type segment in the path (`Other::
/// quote`) is not read.
fn call_callee(expr: &str) -> Option<CallCallee<'_>> {
    let expr = expr.trim();
    if expr.contains("::<") {
        return None;
    }
    let open = expr.find('(')?;
    if matching_paren(expr, open) != Some(expr.len() - 1) {
        return None;
    }
    let callee = expr[..open].trim();
    let name = match callee.rsplit_once("::") {
        Some((path, name))
            if path.split("::").all(|segment| {
                segment
                    .trim()
                    .starts_with(crate::analysis::starts_value_name)
            }) =>
        {
            name
        }
        Some(_) => return None,
        None => callee,
    };
    is_identifier(name).then_some(CallCallee {
        name,
        qualified: callee.contains("::"),
    })
}

/// The names the `use` items of `owner`'s enclosing modules and file bind,
/// or `None` when those scopes cannot be read (the caller then proves no
/// bare call).
pub(in crate::analysis) fn outer_imported_names(
    index: &RustIndex,
    owner: &FunctionSummary,
) -> Option<BTreeSet<String>> {
    let facts = index.files().get(&owner.file)?;
    let scopes = name_scopes_for_fn(&facts.data().source, owner.start_line, &owner.name)?;
    Some(
        scopes
            .scopes
            .iter()
            .filter(|scope| !scope.fn_body)
            .flat_map(|scope| scope.imports.iter().map(|import| import.bound.clone()))
            .collect(),
    )
}

/// Whether every indexed declaration named `callee` is a free function with
/// one bare primitive return (optionally behind one reference), and a bare
/// call is not intercepted by an owner-local binding. This is not general
/// import/module resolution. No such function, an associated item,
/// disagreeing returns, or any non-primitive return proves nothing: a call
/// to a function outside the index (another crate) could return a type
/// that overloads the operator.
fn call_established_primitive(
    callee: CallCallee<'_>,
    offset: usize,
    owner_body: &str,
    outer_imports: Option<&BTreeSet<String>>,
    index: &RustIndex,
) -> bool {
    // A `use` in the owner's enclosing module or file can bind the bare name
    // to a function other than the indexed one. Unreadable enclosing scopes
    // prove nothing. Glob imports and same-named sibling-module items are
    // general module resolution and stay out of scope.
    if !callee.qualified && outer_imports.is_none_or(|imports| imports.contains(callee.name)) {
        return false;
    }
    // Keep the spelled qualification: a value named `fee` cannot shadow
    // `crate::fee(..)`. For a bare call, settle bindings at this initializer,
    // including hoisted imports/items and preceding declaration-only lets.
    // A later let does not shadow this call. Opaque item/statement macros
    // cannot establish the absence of a binding.
    if !callee.qualified
        && fn_call_has_local_binding(owner_body, offset, callee.name) != Some(false)
    {
        return false;
    }
    let mut seen: Option<String> = None;
    for function in index.functions().iter() {
        if function.name != callee.name {
            continue;
        }
        if function.item.container != FunctionContainer::Free || function.item.has_self_param {
            return false;
        }
        let Some(returns) = declared_return_type(function.body.as_str()) else {
            return false;
        };
        if !primitive_binding::type_is_primitive(returns, function, index, TypeSite::Signature) {
            return false;
        }
        match &seen {
            Some(previous) if previous != returns => return false,
            _ => seen = Some(returns.to_string()),
        }
    }
    seen.is_some()
}

/// The declared return type text of a function whose `body` starts at its
/// signature: the tokens between `->` and the body's `{` or `;`, with a
/// `where` clause cut off. `None` when the signature shape is unreadable.
fn declared_return_type(body: &str) -> Option<&str> {
    let at = body.find("fn ")?;
    let open = body[at..].find('(')? + at;
    let close = matching_paren(body, open)?;
    let rest = body[close + 1..].trim_start();
    let rest = rest.strip_prefix("->")?.trim_start();
    let end = rest.find(['{', ';']).unwrap_or(rest.len());
    let token = rest[..end].trim();
    let token = match token.find(" where ") {
        Some(at) => token[..at].trim(),
        None => token,
    };
    (!token.is_empty()).then_some(token)
}

/// Whether `text` is one bare primitive arithmetic type, optionally behind
/// one reference. A generic parameter, a path or a compound type is not.
fn primitive_type_token(text: &str) -> bool {
    let text = text.trim();
    let text = text.strip_prefix("&mut ").unwrap_or(text);
    let text = text.strip_prefix('&').unwrap_or(text).trim();
    matches!(
        text,
        "u8" | "u16"
            | "u32"
            | "u64"
            | "u128"
            | "usize"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "i128"
            | "isize"
            | "f32"
            | "f64"
            | "bool"
    )
}

/// `(name, type)` for each plain `name: Type` parameter of the function
/// whose body text this is. `self`, patterns and unparsable items
/// contribute nothing.
fn owner_param_types(text: &str) -> Vec<(String, String)> {
    let Some(at) = text.find("fn ") else {
        return Vec::new();
    };
    let Some(open) = text[at..].find('(') else {
        return Vec::new();
    };
    let open = open + at;
    let Some(close) = matching_paren(text, open) else {
        return Vec::new();
    };
    top_level_items(&text[open + 1..close])
        .into_iter()
        .filter_map(|item| {
            let (name, ty) = item.split_once(':')?;
            let name = name.trim();
            let name = match name.strip_prefix("mut ") {
                Some(name) => name.trim(),
                None => name,
            };
            is_identifier(name).then(|| (name.to_string(), ty.trim().to_string()))
        })
        .collect()
}

/// Mask line comments while preserving byte offsets into the parsed owner.
fn strip_line_comments(text: &str) -> String {
    let mut masked = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        if let Some((code, _)) = line.split_once("//") {
            masked.push_str(code);
            for byte in line[code.len()..].bytes() {
                masked.push(match byte {
                    b'\r' => '\r',
                    b'\n' => '\n',
                    _ => ' ',
                });
            }
        } else {
            masked.push_str(line);
        }
    }
    masked
}

/// Whether `expr` is an arithmetic combination of established names, numeric or
/// bool literals, and `as` casts to primitive types, using only the
/// accepted operators (with unary `-`, `!`, `&`). A word directly followed
/// by `(` is a call and proves nothing; any other character shape — a
/// stray `.`, a path, an index, a macro — refuses.
fn arithmetic_established(
    expr: &str,
    established: &[String],
    owner: &FunctionSummary,
    index: &RustIndex,
    offset: usize,
) -> bool {
    let bytes = expr.as_bytes();
    if !expr.is_ascii() {
        return false;
    }
    let mut depth = 0i32;
    let mut at = 0usize;
    let mut expecting_cast = false;
    while at < bytes.len() {
        match bytes[at] {
            byte if byte.is_ascii_whitespace() => at += 1,
            b'0'..=b'9' => {
                if expecting_cast {
                    return false;
                }
                expecting_cast = false;
                at += 1;
                while at < bytes.len()
                    && ((bytes[at].is_ascii_alphanumeric() || !bytes[at].is_ascii())
                        || bytes[at] == b'_')
                {
                    at += 1;
                }
                // One fractional dot between digits is part of a float
                // literal; any other `.` refuses.
                if at < bytes.len() && bytes[at] == b'.' {
                    if at + 1 < bytes.len()
                        && bytes[at + 1].is_ascii_digit()
                        && bytes[at - 1].is_ascii_digit()
                    {
                        at += 1;
                        while at < bytes.len()
                            && ((bytes[at].is_ascii_alphanumeric() || !bytes[at].is_ascii())
                                || bytes[at] == b'_')
                        {
                            at += 1;
                        }
                    } else {
                        return false;
                    }
                }
            }
            byte if (byte.is_ascii_alphabetic() || !byte.is_ascii()) || byte == b'_' => {
                let start = at;
                while at < bytes.len()
                    && ((bytes[at].is_ascii_alphanumeric() || !bytes[at].is_ascii())
                        || bytes[at] == b'_')
                {
                    at += 1;
                }
                let word = &expr[start..at];
                if expecting_cast {
                    if !primitive_binding::type_is_primitive(
                        word,
                        owner,
                        index,
                        TypeSite::Cast(offset + start),
                    ) {
                        return false;
                    }
                    expecting_cast = false;
                } else if word == "as" {
                    expecting_cast = true;
                } else if word != "true"
                    && word != "false"
                    && !established.iter().any(|name| name == word)
                {
                    return false;
                }
                if expr[at..].trim_start().starts_with('(') {
                    return false;
                }
            }
            b'(' => {
                depth += 1;
                expecting_cast = false;
                at += 1;
            }
            b')' => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
                at += 1;
            }
            b'+' | b'-' | b'*' | b'/' | b'%' | b'|' | b'^' | b'&' | b'!' => {
                expecting_cast = false;
                at += 1;
            }
            _ => return false,
        }
    }
    depth == 0 && !expecting_cast
}

/// The other `field: operand` initializers of the struct literal that holds
/// `expression` in `body`, each with a plain identifier value. Shorthand
/// `operand,` names a field of the same name.
fn sibling_initializers<'a>(body: &'a str, expression: &str) -> Option<Vec<(&'a str, &'a str)>> {
    let expression = expression.trim();
    let at = body.find(expression)?;
    let first = expression.chars().next()?;
    if body[at + first.len_utf8()..].contains(expression) {
        return None;
    }
    let open = enclosing_open_brace(body, at)?;
    let close = matching_close_brace(body, open)?;
    let inner = &body[open + 1..close];
    // Commas inside a string or comment (`note: "x, subtotal_cents: subtotal"`)
    // would split into fabricated initializers, so such a literal is not read.
    if inner.contains(['"', '\'']) || inner.contains("//") || inner.contains("/*") {
        return None;
    }
    let mut siblings = Vec::new();
    for item in top_level_items(inner) {
        let (name, value) = match item.split_once(':') {
            Some((name, value)) => (name.trim(), value.trim()),
            None => (item, item),
        };
        if is_identifier(name) && is_identifier(value) {
            siblings.push((name, value));
        }
    }
    Some(siblings)
}

/// The `{` that opens the innermost brace group containing `at`.
fn enclosing_open_brace(body: &str, at: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, byte) in body.as_bytes()[..at].iter().enumerate().rev() {
        match byte {
            b'}' => depth += 1,
            b'{' if depth == 0 => return Some(offset),
            b'{' => depth -= 1,
            _ => {}
        }
    }
    None
}

fn matching_close_brace(body: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, byte) in body.bytes().enumerate().skip(open) {
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(offset);
                }
            }
            _ => {}
        }
    }
    None
}

/// Comma-separated items of `text` at bracket depth zero, trimmed and
/// non-empty.
pub(super) fn top_level_items(text: &str) -> Vec<&str> {
    let mut items = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (offset, byte) in text.bytes().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                items.push(text[start..offset].trim());
                start = offset + 1;
            }
            _ => {}
        }
    }
    items.push(text[start..].trim());
    items.into_iter().filter(|item| !item.is_empty()).collect()
}

/// `(receiver, field, expected)` for each exact `assert_eq!(receiver.field,
/// expected)` in `test`, either argument order.
fn exact_field_pins(test: &TestSummary) -> Vec<(String, String, String)> {
    test.assertions
        .iter()
        .filter(|assertion| assertion.kind == OracleKind::ExactValue)
        .filter_map(|assertion| exact_field_pins_of(&assertion.text))
        .collect()
}

/// One `assert_eq!(receiver.field, expected)` with exactly two arguments
/// and a literal expected side: an integer (digit separators removed), a
/// string, a char or a bool. A non-literal expected side (`it.next()`,
/// `expected`) may differ between two pins with the same text.
fn exact_field_pins_of(text: &str) -> Option<(String, String, String)> {
    let inner = text
        .trim()
        .strip_prefix("assert_eq!(")?
        .trim_end_matches(';')
        .strip_suffix(')')?;
    let items = top_level_items(inner);
    let [first, second] = items.as_slice() else {
        return None;
    };
    let (receiver, field, expected) = field_read(first)
        .map(|(receiver, field)| (receiver, field, *second))
        .or_else(|| field_read(second).map(|(receiver, field)| (receiver, field, *first)))?;
    let expected = literal_value(expected)?;
    Some((receiver.to_string(), field.to_string(), expected))
}

fn literal_value(text: &str) -> Option<String> {
    let text = text.trim();
    let digits = text.strip_prefix('-').unwrap_or(text);
    if !digits.is_empty()
        && digits
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'_')
    {
        return Some(text.replace('_', ""));
    }
    let quoted = text.len() >= 2
        && ((text.starts_with('"') && text.ends_with('"'))
            || (text.starts_with('\'') && text.ends_with('\'')));
    (quoted || text == "true" || text == "false").then(|| text.to_string())
}

/// Occurrences of `word` in `text` not joined to an identifier character on
/// either side.
pub(super) fn whole_word_count(text: &str, word: &str) -> usize {
    let is_ident = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    text.match_indices(word)
        .filter(|(at, _)| {
            !text[..*at].chars().next_back().is_some_and(is_ident)
                && !text[at + word.len()..].chars().next().is_some_and(is_ident)
        })
        .count()
}

/// Whether every statement of `body` is `let <receiver> = ..` for one of
/// `receivers`, or an assertion macro that names no `owner_name` and uses each
/// receiver only as a plain field read. Line comments are dropped; anything
/// else (a helper call, another binding, an attribute) returns `false`.
fn only_bindings_and_field_reads(body: &str, receivers: &[&str], owner_name: &str) -> bool {
    let text = body
        .lines()
        .map(|line| line.split_once("//").map_or(line, |(code, _)| code))
        .collect::<Vec<_>>()
        .join("\n");
    let inner = match text.find('{') {
        Some(open) if text[..open].contains("fn ") => text[open + 1..]
            .trim_end()
            .strip_suffix('}')
            .unwrap_or(&text[open + 1..]),
        _ => text.as_str(),
    };
    inner
        .split(';')
        .map(str::trim)
        .filter(|statement| !statement.is_empty())
        .all(|statement| {
            if let Some(rest) = statement.strip_prefix("let ") {
                // The whole statement, so a transform chained on the next
                // line (`let q = quote(2_500, 4)\n    .with_coupon(500)`)
                // is seen too.
                let Some((name, value)) = rest.split_once('=') else {
                    return false;
                };
                let name = name.split(':').next().unwrap_or_default().trim();
                return receivers.contains(&name) && is_bare_owner_call(value, owner_name);
            }
            // An assertion macro whose own parenthesis is the only bracket: a
            // helper inside it (`assert_eq!(make_quote(1_000, 1), ..)`,
            // `make_quote![..]`) or a helper named `assert_*` may run the
            // owner and see the operand. Only the standard assertion macros
            // are read; a custom `assert_quote_ok!(..)` may call the owner.
            let macro_name_len = statement
                .find(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
                .unwrap_or(statement.len());
            matches!(
                &statement[..macro_name_len],
                "assert"
                    | "assert_eq"
                    | "assert_ne"
                    | "debug_assert"
                    | "debug_assert_eq"
                    | "debug_assert_ne"
            ) && statement[macro_name_len..].starts_with("!(")
                && statement.matches(['(', '[', '{']).count() == 1
                && whole_word_count(statement, owner_name) == 0
                && !receivers
                    .iter()
                    .any(|receiver| uses_more_than_field_reads(statement, receiver))
        })
}

/// Whether `text` uses `receiver` other than as a plain field read
/// (`q.total_cents`): the whole value, a method call, or a reference.
fn uses_more_than_field_reads(text: &str, receiver: &str) -> bool {
    let is_ident = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    text.match_indices(receiver).any(|(at, _)| {
        if text[..at].chars().next_back().is_some_and(is_ident) {
            return false;
        }
        let rest = &text[at + receiver.len()..];
        if rest.chars().next().is_some_and(is_ident) {
            return false;
        }
        let Some(after_dot) = rest.strip_prefix('.') else {
            return true;
        };
        let name_len = after_dot
            .find(|ch: char| !is_ident(ch))
            .unwrap_or(after_dot.len());
        name_len == 0 || after_dot[name_len..].trim_start().starts_with(['(', ':'])
    })
}

/// `q.total_cents` -> `("q", "total_cents")`.
fn field_read(text: &str) -> Option<(&str, &str)> {
    let (receiver, field) = text.trim().split_once('.')?;
    (is_identifier(receiver) && is_identifier(field)).then_some((receiver, field))
}

/// Whether `body` binds `receiver` exactly once, straight from a call to
/// `owner_name`: `let q = quote(..)` or `let q = crate::quote(..)`. A second
/// `let q` may shadow the owner's value (`let q = q.with_coupon(..)`).
fn bound_once_from_owner_call(body: &str, receiver: &str, owner_name: &str) -> bool {
    let bindings = body
        .lines()
        .filter_map(|line| {
            let rest = line.trim().strip_prefix("let ")?;
            let (name, value) = rest.split_once('=')?;
            let name = name.trim();
            let name = name.split(':').next().unwrap_or(name).trim();
            (name == receiver).then_some(value)
        })
        .collect::<Vec<_>>();
    let [value] = bindings.as_slice() else {
        return false;
    };
    let value = value.split_once("//").map_or(*value, |(code, _)| code);
    is_bare_owner_call(value, owner_name)
}

/// Whether `value` is exactly one call to `owner_name` (`quote(..)`,
/// `crate::quote(..)`), with nothing chained after it.
fn is_bare_owner_call(value: &str, owner_name: &str) -> bool {
    let value = value.trim().trim_end_matches(';').trim_end();
    let Some(open) = value.find('(') else {
        return false;
    };
    // The call must be the whole initializer: a chained transform
    // (`quote(100, 1).with_coupon(50)`) can make the pins agree without the
    // owner's own result doing so.
    if matching_paren(value, open) != Some(value.len() - 1) {
        return false;
    }
    let callee = value[..open].trim();
    // A path through modules only (`crate::quote`, `pricing::quote`); a type
    // segment (`Other::quote`) names a different function.
    callee
        .rsplit_once("::")
        .map_or(callee == owner_name, |(path, name)| {
            name == owner_name
                && path.split("::").all(|segment| {
                    segment
                        .trim()
                        .starts_with(crate::analysis::starts_value_name)
                })
        })
}

/// The byte index of the `)` closing the `(` at `open`.
pub(super) fn matching_paren(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (at, ch) in text[open..].char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(open + at);
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether `body` holds a construct that may skip or repeat a statement:
/// a condition, a match, a loop, a closure, an early exit, `?` or a
/// short-circuit `&&`/`||`. Comments and strings count too, which only
/// refuses more.
pub(super) fn has_control_flow(body: &str) -> bool {
    [
        "if", "match", "for", "while", "loop", "return", "break", "continue",
    ]
    .iter()
    .any(|word| whole_word_count(body, word) > 0)
        || body.contains(['?', '|'])
        || body.contains("&&")
}

pub(super) fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|first| first.is_alphabetic() || first == '_')
        && chars.all(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
}

#[cfg(test)]
mod tests;
