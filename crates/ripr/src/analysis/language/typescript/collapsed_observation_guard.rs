//! #17980: an asserted expression that maps the old and the new returned
//! literal to one value cannot tell them apart.
//!
//! `expect(role("bo").length).toBe(4)` names the owner call, but `.length`
//! is 4 for `"user"` and for `"mate"`. When the changed line is the owner's
//! only `return` and returns a plain literal before and after, the asserted
//! projection of the owner call (`.length`, `[n]`, `.at(n)`,
//! `.includes(literal)`, and `===` / `!==` / `==` / `!=` against a literal)
//! is computed for both literals. A relational comparison compared with
//! `true` / `false` is not exact at all (rule 9b, #18871), so it never
//! reaches this module; an equality comparison keeps its exact grade there
//! and is read here (#19028). Equal results mean the assertion reads a value the change
//! does not move, as a read of a sibling field does (RIPR-SPEC-0243 rule 24).
//!
//! #21734: the same judgment for one field of a returned object literal.
//! `expect(make().label.length)` is 3 for `{ label: 'yes' }` and for
//! `{ label: 'yep' }`. The projected base is then `<owner call>.<field>`.
//!
//! Everything this module cannot compute keeps the existing credit: a
//! returned expression that is not a plain literal, an owner with a second
//! `return`, a `return` inside a block, a nested function or class, a method
//! owner, an `async` or generator owner, any other projection, and a
//! projection whose base is not exactly one owner call.

use super::classifier::{
    balanced_close_offset, observed_is_one_owner_call_spelling, single_local_initializer,
    ts_mask_literals_and_comments, ts_references_identifier,
};
use super::probe_shape::returned_object_fields;
use super::{OwnerKind, TypeScriptAssertion, TypeScriptOwner, TypeScriptTest};

/// A value a plain literal or one of the read projections can be.
#[derive(Clone, Debug, PartialEq)]
enum Value {
    Str(String),
    /// A finite number. `-0` and `0` compare equal here, as `.includes`
    /// compares them; see [`only_zero_sign_differs`] for `toBe`.
    Num(f64),
    Bool(bool),
    Null,
    Undefined,
}

#[derive(Clone, Debug, PartialEq)]
enum Literal {
    Scalar(Value),
    Array(Vec<Value>),
}

/// The literals the owner's only `return` gave before and after the change:
/// the returned value itself, or each changed field of a returned object
/// literal.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TypeScriptChangedReturnLiteral {
    values: Vec<ChangedValue>,
}

#[derive(Clone, Debug, PartialEq)]
struct ChangedValue {
    /// The returned object's field; `None` for the returned value itself.
    field: Option<String>,
    old: Literal,
    new: Literal,
}

#[derive(Clone, Debug, PartialEq)]
enum Projection {
    Length,
    /// `[n]` or `.at(n)`; a negative index counts from the end (`.at` only).
    Index(i64),
    Includes(Value),
    /// `=== literal` and its three siblings. Negation is not kept: it cannot
    /// make two equal results differ.
    Equals {
        literal: Value,
        loose: bool,
    },
}

/// The changed literal pair, when `new_line` and `old_line` are both
/// `return <plain literal>;` (closing `;` included) with different literals and the owner is a
/// function or arrow whose source holds exactly one `return`, directly in
/// its body (not inside a block or an object member), no nested function or
/// class, and no `async`, generator or `finally` form. `None` otherwise.
pub(crate) fn ts_changed_return_literal(
    owner: &TypeScriptOwner,
    old_line: Option<&str>,
    new_line: &str,
) -> Option<TypeScriptChangedReturnLiteral> {
    let old = returned_literal(old_line?)?;
    let new = returned_literal(new_line)?;
    if old == new {
        return None;
    }
    sole_direct_return(owner)?;
    Some(TypeScriptChangedReturnLiteral {
        values: vec![ChangedValue {
            field: None,
            old,
            new,
        }],
    })
}

/// #21734: the changed plain-literal fields of the object literal that the
/// owner's only `return` returns, on one line or one field per line.
/// `changed_index` is the changed line's offset in the owner's source.
///
/// `None` when the owner fails [`sole_direct_return`]; when the literal is
/// not the whole returned expression or holds a comment; when a member is
/// not a simple `key: value` (shorthand, spread, computed or quoted key,
/// method, accessor); when a key repeats or is `__proto__`; when the two
/// versions list different keys; when a changed field is not a plain literal
/// on both sides; when anything outside the literal changed; when the owner
/// names itself; or when the owner's source is not ASCII.
pub(crate) fn ts_changed_return_field(
    owner: &TypeScriptOwner,
    changed_index: Option<usize>,
    old_line: Option<&str>,
    new_line: &str,
) -> Option<TypeScriptChangedReturnLiteral> {
    let (old_line, changed) = (old_line?, changed_index?);
    let return_at = sole_direct_return(owner)?;
    let source = owner.source_text.as_deref()?;
    if names_itself(owner, source) {
        return None;
    }
    let old_source = old_owner_source(source, changed, old_line, new_line)?;
    let new = returned_fields(source, return_at)?;
    // The `return` sits after the changed line when that line precedes it.
    let old_return_at = sole_return_offset(&ts_mask_literals_and_comments(&old_source))?;
    let old = returned_fields(&old_source, old_return_at)?;
    // Another statement on the changed line may have changed with the field,
    // and the test can fail on that.
    if source.get(..new.open)? != old_source.get(..old.open)?
        || source.get(new.end..)? != old_source.get(old.end..)?
    {
        return None;
    }
    let (old, new) = (old.fields, new.fields);
    if old.len() != new.len() {
        return None;
    }
    let mut values = Vec::new();
    for ((old_key, old_value), (key, new_value)) in old.into_iter().zip(new) {
        if old_key != key {
            return None;
        }
        if old_value == new_value {
            continue;
        }
        // A sibling that changed in any other way (`a.b` to `a.b.c`) can make
        // the call itself fail.
        let (old, new) = (plain_literal(&old_value)?, plain_literal(&new_value)?);
        if old != new {
            values.push(ChangedValue {
                field: Some(key),
                old,
                new,
            });
        }
    }
    (!values.is_empty()).then_some(TypeScriptChangedReturnLiteral { values })
}

/// The owner's source before the change: `source` with its line `changed`
/// put back to `old_line`. The owner's source starts at the function itself,
/// so on its first and last lines the diff line also holds what surrounds it
/// (`export `, `;`), which both versions of the diff line must share.
fn old_owner_source(
    source: &str,
    changed: usize,
    old_line: &str,
    new_line: &str,
) -> Option<String> {
    let mut lines: Vec<&str> = source.split('\n').collect();
    let line = *lines.get(changed)?;
    let (lead, tail) = new_line.trim().split_once(line.trim())?;
    if (!lead.is_empty() && changed != 0) || (!tail.is_empty() && changed + 1 != lines.len()) {
        return None;
    }
    let old = old_line.trim().strip_prefix(lead)?.strip_suffix(tail)?;
    let replaced = line.replacen(line.trim(), old, 1);
    *lines.get_mut(changed)? = &replaced;
    Some(lines.join("\n"))
}

/// The object literal returned at `return_at`: its `(key, value)` fields and
/// the byte range `open..end` it takes in the source.
struct ReturnedLiteral {
    fields: Vec<(String, String)>,
    open: usize,
    end: usize,
}

/// The fields of the object literal returned at `return_at`, when that
/// literal is the whole returned expression.
fn returned_fields(source: &str, return_at: usize) -> Option<ReturnedLiteral> {
    let masked = ts_mask_literals_and_comments(source);
    if !source.is_ascii() || masked.len() != source.len() {
        return None;
    }
    let after = masked.get(return_at + "return".len()..)?;
    // A line break right after `return` returns `undefined` (ASI).
    let rest = after.trim_start_matches([' ', '\t']);
    let parenthesized = rest.starts_with('(');
    let rest = if parenthesized {
        rest.get(1..)?.trim_start()
    } else {
        rest
    };
    if !rest.starts_with('{') {
        return None;
    }
    let open = masked.len() - rest.len();
    let mut depth = 0usize;
    let close = rest.char_indices().find_map(|(at, character)| {
        match character {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            _ => return None,
        }
        (depth == 0).then_some(open + at)
    })?;
    let mut tail = masked.get(close + 1..)?.trim_start();
    if parenthesized {
        tail = tail.strip_prefix(')')?.trim_start();
    }
    // Nothing is chained onto the literal.
    if !(tail.starts_with(';') || tail.starts_with('}')) {
        return None;
    }
    let literal = source.get(open..=close)?;
    // A comment opener outside a string: the mask keeps the quotes and blanks
    // what they hold, so an odd count of one before it means a string.
    let in_string = |at: usize| {
        masked.get(open..open + at).is_some_and(|before| {
            ['\'', '"', '`']
                .iter()
                .any(|quote| before.matches(*quote).count() % 2 == 1)
        })
    };
    if literal
        .match_indices("//")
        .chain(literal.match_indices("/*"))
        .any(|(at, _)| !in_string(at))
    {
        return None;
    }
    let literal = literal.replace(['\r', '\n'], " ");
    let fields = returned_object_fields(&format!("return {literal}"))?;
    fields
        .iter()
        .enumerate()
        .all(|(index, (key, _))| {
            key != "__proto__" && !fields.iter().skip(index + 1).any(|(later, _)| later == key)
        })
        .then_some(ReturnedLiteral {
            fields,
            open,
            end: close + 1,
        })
}

/// The offset of the first whole-word `return` in `masked`.
fn sole_return_offset(masked: &str) -> Option<usize> {
    masked.match_indices("return").find_map(|(at, word)| {
        let before = masked.get(..at)?.chars().next_back();
        let after = masked.get(at + word.len()..)?.chars().next();
        (!before.is_some_and(is_word) && !after.is_some_and(is_word)).then_some(at)
    })
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// The offset of the owner's `return` in its masked source, when the owner
/// is a function or arrow whose source holds exactly one `return`, directly
/// in its body, with no nested function or class and no `async`, generator
/// or `finally` form.
fn sole_direct_return(owner: &TypeScriptOwner) -> Option<usize> {
    if !matches!(
        owner.owner_kind,
        OwnerKind::Function | OwnerKind::ArrowFunction
    ) {
        return None;
    }
    let masked = ts_mask_literals_and_comments(owner.source_text.as_deref()?);
    let words = |word: &str| {
        masked
            .split(|c: char| !is_word(c))
            .filter(|token| *token == word)
            .count()
    };
    let function_heads = words("function") + masked.matches("=>").count();
    // The `return` sits directly in the owner's body: one brace is open.
    // The keyword is found as a whole word, as it is counted, so a name
    // such as `returnValue` is not taken for it.
    let return_at = sole_return_offset(&masked)?;
    let before_return = masked.get(..return_at)?;
    let open_braces = before_return.matches('{').count();
    let closed_braces = before_return.matches('}').count();
    (words("return") == 1
        && open_braces == closed_braces + 1
        && function_heads <= 1
        && words("async") == 0
        && words("yield") == 0
        && words("finally") == 0
        && words("class") == 0
        && !masked.contains("function*")
        && !masked.contains("function *"))
    .then_some(return_at)
}

/// The changed literal pair of one `return <plain literal>;` line, whatever
/// else the owner returns. Only a caller that already knows the call runs this
/// `return`, or that keeps its verdict on a pair, may read it.
pub(crate) fn ts_changed_literal_of_return(
    old_line: Option<&str>,
    new_line: &str,
) -> Option<TypeScriptChangedReturnLiteral> {
    let old = returned_literal(old_line?)?;
    let new = returned_literal(new_line)?;
    (old != new).then(|| TypeScriptChangedReturnLiteral {
        values: vec![ChangedValue {
            field: None,
            old,
            new,
        }],
    })
}

impl TypeScriptChangedReturnLiteral {
    /// `true` when `observed` is one owner call under a projection this
    /// module computes, and the projection of the old literal differs from
    /// the projection of the new one. The computed pair is the stronger
    /// reading, so a rule that lowers a projection by its kind alone
    /// (#18185: `.length`, `.includes(..)`) steps aside for it.
    pub(crate) fn separated_by(
        &self,
        observed: &str,
        owner_names: &[&str],
        owner_receivers: &[String],
    ) -> bool {
        // #21734 only withholds: a field read keeps the #18185 reading.
        self.values.iter().all(|value| value.field.is_none())
            && self.projections_differ(observed, owner_names, owner_receivers) == Some(true)
    }

    /// Whether the computed projection of the old literal differs from that
    /// of the new one; `None` when `observed` is not a projection this
    /// module computes, for both literals, of one owner call (or of that
    /// call's changed field).
    fn projections_differ(
        &self,
        observed: &str,
        owner_names: &[&str],
        owner_receivers: &[String],
    ) -> Option<bool> {
        let (base, projection) =
            split_comparison(observed.trim()).or_else(|| split_projection(observed.trim()))?;
        let is_owner_call = |call: &str| {
            owner_names
                .iter()
                .any(|name| observed_is_one_owner_call_spelling(call, name, owner_receivers))
        };
        let value = self.values.iter().find(|value| match &value.field {
            None => is_owner_call(base),
            Some(field) => base
                .rsplit_once('.')
                .is_some_and(|(call, read)| read.trim() == field && is_owner_call(call.trim_end())),
        })?;
        let old = project(&value.old, &projection)?;
        let new = project(&value.new, &projection)?;
        // A field read of `-0` against `0` keeps the reading it had.
        if value.field.is_some() && only_zero_sign_differs(&old, &new) {
            return None;
        }
        Some(old != new)
    }

    /// `true` when `text` reads a part of the owner's result that the change
    /// moves. An unchanged field, or a projection that is the same for both
    /// values, does not count. A local with one plain initializer is read
    /// through once.
    fn rereads_moved_result(
        &self,
        text: &str,
        test: &TypeScriptTest,
        owner_names: &[&str],
        owner_receivers: &[String],
    ) -> bool {
        if self.names_moved_result(text, owner_names, owner_receivers) {
            return true;
        }
        let masked = ts_mask_literals_and_comments(text);
        let mut words: Vec<&str> = masked
            .split(|c: char| !is_word(c))
            .filter(|word| word.starts_with(|c: char| !c.is_ascii_digit()))
            .collect();
        words.sort_unstable();
        words.dedup();
        words.into_iter().any(|word| {
            if owner_names.contains(&word) {
                return false;
            }
            let Some(local) = single_local_initializer(test, word) else {
                return false;
            };
            let initializer = local.initializer.trim();
            let holds_result = owner_names.iter().any(|name| {
                observed_is_one_owner_call_spelling(initializer, name, owner_receivers)
            });
            if holds_result && masked.len() == text.len() {
                let read_through = replace_word(text, &masked, word, initializer);
                self.names_moved_result(&read_through, owner_names, owner_receivers)
            } else {
                self.names_moved_result(initializer, owner_names, owner_receivers)
            }
        })
    }

    fn names_moved_result(
        &self,
        text: &str,
        owner_names: &[&str],
        owner_receivers: &[String],
    ) -> bool {
        let masked = ts_mask_literals_and_comments(text);
        if masked.len() != text.len() {
            return owner_names
                .iter()
                .any(|name| ts_references_identifier(&masked, name));
        }
        owner_names.iter().any(|name| {
            word_offsets(&masked, name).any(|at| {
                if member_receiver(&masked, at)
                    .is_some_and(|receiver| !owner_receivers.iter().any(|own| own == receiver))
                {
                    return false;
                }
                self.moved_result_at(text, &masked, at, name)
                    .unwrap_or(true)
            })
        })
    }

    /// Whether the owner named at `at` is read in a part the change moves;
    /// `None` when that read is not a call followed by a field.
    fn moved_result_at(&self, text: &str, masked: &str, at: usize, name: &str) -> Option<bool> {
        let after_name = masked.get(at + name.len()..)?;
        let inner = after_name.trim_start().strip_prefix('(')?;
        let after_call = inner.get(balanced_close_offset(inner)? + 1..)?;
        let member = after_call.trim_start().strip_prefix('.')?.trim_start();
        let key_len = member.find(|c| !is_word(c)).unwrap_or(member.len());
        let (key, rest) = member.split_at_checked(key_len)?;
        if key.is_empty() {
            return None;
        }
        if !self
            .values
            .iter()
            .any(|value| value.field.as_deref() == Some(key))
        {
            return Some(false);
        }
        let end = masked.len() - rest.len() + projection_len(rest)?;
        let read = text.get(at..end)?;
        Some(self.projections_differ(read, &[name], &[]) != Some(false))
    }

    /// `true` when `assertion` cannot notice the change: its observed
    /// projection is the same for both literals and, for a changed field
    /// (#21734), nothing else in the assertion reads a part of the owner's
    /// result that moved. The owner's own arguments, the expected side and a
    /// message that runs code can each fail the test.
    pub(crate) fn rules_out(
        &self,
        test: &TypeScriptTest,
        assertion: &TypeScriptAssertion,
        owner_names: &[&str],
        owner_receivers: &[String],
    ) -> bool {
        let Some(observed) = assertion.observed_expression.as_deref() else {
            return false;
        };
        if self.projections_differ(observed, owner_names, owner_receivers) != Some(false) {
            return false;
        }
        if self.values.iter().all(|value| value.field.is_none()) {
            return true;
        }
        let rereads =
            |text: &str| self.rereads_moved_result(text, test, owner_names, owner_receivers);
        let arguments = observed.split_once('(').map(|(_, rest)| rest);
        !arguments.is_some_and(rereads)
            && !assertion
                .dynamic_expected_text
                .as_deref()
                .is_some_and(rereads)
            && !later_arguments(&test.body_text, observed.trim())
                .into_iter()
                .any(|message| runs_other_code(message, owner_names) && rereads(message))
    }
}

/// The argument text after each `<observed>,` in the test body: an
/// assertion's message, and the expected side of an `assert.equal` form.
fn later_arguments<'t>(body: &'t str, observed: &str) -> Vec<&'t str> {
    body.match_indices(observed)
        .filter_map(|(at, _)| {
            let rest = body
                .get(at + observed.len()..)?
                .trim_start()
                .strip_prefix(',')?;
            rest.get(..balanced_close_offset(rest)?)
        })
        .collect()
}

/// `true` when `message` calls anything but the owner or a plain formatter.
/// A message that only prints the result cannot fail the test.
fn runs_other_code(message: &str, owner_names: &[&str]) -> bool {
    let masked = ts_mask_literals_and_comments(message);
    masked.match_indices('(').any(|(at, _)| {
        let before = masked.get(..at).unwrap_or_default().trim_end();
        let callee = before.rsplit(|c| !is_word(c)).next().unwrap_or_default();
        if callee.is_empty() {
            return before.ends_with([')', ']']);
        }
        !owner_names.contains(&callee) && !matches!(callee, "stringify" | "String")
    })
}

/// The offsets of `word` in `masked` as a whole word.
fn word_offsets<'t>(masked: &'t str, word: &'t str) -> impl Iterator<Item = usize> + 't {
    masked.match_indices(word).filter_map(move |(at, _)| {
        let before = masked.get(..at)?.chars().next_back();
        let after = masked.get(at + word.len()..)?.chars().next();
        (!before.is_some_and(is_word) && !after.is_some_and(is_word)).then_some(at)
    })
}

/// The name before the `.` that precedes `at`; `None` when the word at `at`
/// is not a member (a spread `...` is not a member read).
fn member_receiver(masked: &str, at: usize) -> Option<&str> {
    let before = masked.get(..at)?.trim_end();
    if before.ends_with("...") {
        return None;
    }
    before
        .strip_suffix('.')?
        .trim_end()
        .rsplit(|c| !is_word(c))
        .next()
}

/// `text` with each bare `word` replaced by `value`.
fn replace_word(text: &str, masked: &str, word: &str, value: &str) -> String {
    let mut replaced = String::new();
    let mut from = 0;
    for at in word_offsets(masked, word) {
        if member_receiver(masked, at).is_some() {
            continue;
        }
        replaced.push_str(text.get(from..at).unwrap_or_default());
        replaced.push_str(value);
        from = at + word.len();
    }
    replaced.push_str(text.get(from..).unwrap_or_default());
    replaced
}

/// The length of the projection that `rest` starts with.
fn projection_len(rest: &str) -> Option<usize> {
    if let Some(after) = rest.strip_prefix(".length") {
        return (!after.starts_with(is_word)).then_some(".length".len());
    }
    if rest.starts_with('[') {
        return rest.find(']').map(|at| at + 1);
    }
    [".at(", ".includes("].iter().find_map(|open| {
        let inner = rest.strip_prefix(open)?;
        Some(open.len() + balanced_close_offset(inner)? + 1)
    })
}

/// `true` when the owner's body names the owner: a call to itself can fail
/// on the changed result before the caller reads it.
fn names_itself(owner: &TypeScriptOwner, source: &str) -> bool {
    let masked = ts_mask_literals_and_comments(source);
    word_offsets(&masked, &owner.name).any(|at| {
        let before = masked.get(..at).unwrap_or_default().trim_end();
        let after = masked.get(at + owner.name.len()..).unwrap_or_default();
        !before.ends_with("function")
            && member_receiver(&masked, at).is_none()
            && !after.trim_start().starts_with(':')
    })
}

fn returned_literal(line: &str) -> Option<Literal> {
    let expression = line.trim().strip_prefix("return ")?.trim();
    // The closing `;` shows that the literal is the whole returned
    // expression: without it the next line may continue the expression
    // (`return ["a", "b"]` followed by `.slice(1);`).
    plain_literal(expression.strip_suffix(';')?)
}

/// A plain scalar, or a one-line array of plain scalars.
fn plain_literal(expression: &str) -> Option<Literal> {
    let expression = expression.trim();
    if let Some(inner) = expression
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
    {
        return array_elements(inner).map(Literal::Array);
    }
    scalar(expression).map(Literal::Scalar)
}

/// The elements of an array literal body: plain scalars separated by commas,
/// with an optional trailing comma. A hole, a spread or a nested value reads
/// `None`.
fn array_elements(inner: &str) -> Option<Vec<Value>> {
    let mut elements = Vec::new();
    let mut quote: Option<char> = None;
    let mut start = 0;
    for (offset, character) in inner.char_indices() {
        match quote {
            Some(open) if character == open => quote = None,
            Some(_) => {}
            None if matches!(character, '"' | '\'') => quote = Some(character),
            None if character == ',' => {
                elements.push(scalar(inner.get(start..offset)?)?);
                start = offset + 1;
            }
            None => {}
        }
    }
    let last = inner.get(start..)?;
    if !last.trim().is_empty() {
        elements.push(scalar(last)?);
    }
    Some(elements)
}

/// A plain scalar literal: an ASCII quoted string without escapes, a finite
/// decimal number, `true`, `false`, `null` or `undefined`.
fn scalar(text: &str) -> Option<Value> {
    let text = text.trim();
    match text {
        "true" => return Some(Value::Bool(true)),
        "false" => return Some(Value::Bool(false)),
        "null" => return Some(Value::Null),
        "undefined" => return Some(Value::Undefined),
        _ => {}
    }
    let mut characters = text.chars();
    if let (Some(open @ ('"' | '\'')), Some(close)) = (characters.next(), characters.next_back()) {
        let inner = characters.as_str();
        return (open == close && inner.is_ascii() && !inner.contains([open, '\\', '\n']))
            .then(|| Value::Str(inner.to_string()));
    }
    number(text).map(Value::Num)
}

fn number(text: &str) -> Option<f64> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    (digits.starts_with(|c: char| c.is_ascii_digit())
        && digits.ends_with(|c: char| c.is_ascii_digit())
        && digits.chars().all(|c| c.is_ascii_digit() || c == '.')
        && digits.matches('.').count() <= 1)
        .then(|| text.parse::<f64>().ok())
        .flatten()
        .filter(|value| value.is_finite())
}

/// `true` for `0` and `-0`, which `toBe` and `toEqual` tell apart.
fn only_zero_sign_differs(old: &Value, new: &Value) -> bool {
    let zero = |value: &f64| value.abs().to_bits() == 0;
    matches!((old, new), (Value::Num(a), Value::Num(b))
        if zero(a) && zero(b) && a.is_sign_negative() != b.is_sign_negative())
}

fn count_value(count: usize) -> Option<Value> {
    u32::try_from(count).ok().map(f64::from).map(Value::Num)
}

/// `observed` split into an operand and an equality with a plain literal, in
/// either order. Parentheses, `!(..)`, `Boolean(..)`, a one-element `[..]`,
/// `Promise.resolve(..)` and a further comparison with `true` / `false`
/// around the comparison are removed: each keeps two equal results equal.
fn split_comparison(observed: &str) -> Option<(&str, Projection)> {
    let mut text = observed;
    while let Some(inner) = [
        ("!(", ')'),
        ("Boolean(", ')'),
        ("Promise.resolve(", ')'),
        ("(", ')'),
        ("[", ']'),
    ]
    .iter()
    .find_map(|(open, close)| text.strip_prefix(open)?.strip_suffix(*close))
    {
        text = inner.trim();
    }
    // The longer spelling first: `!==` holds `!=`, and `===` holds `==`.
    let split = ["!==", "===", "!=", "=="].iter().find_map(|operator| {
        let loose = operator.len() == 2;
        let equals = |literal| Projection::Equals { literal, loose };
        let right = text
            .rsplit_once(operator)
            .and_then(|(base, value)| Some((base.trim(), equals(scalar(value)?))));
        right.or_else(|| {
            let (value, base) = text.split_once(operator)?;
            Some((base.trim(), equals(scalar(value)?)))
        })
    })?;
    // `(f(x) === 5) === false` compares the inner result again.
    if let (
        base,
        Projection::Equals {
            literal: Value::Bool(_),
            ..
        },
    ) = &split
        && let Some(inner) = split_comparison(base)
    {
        return Some(inner);
    }
    Some(split)
}

/// `observed` split into the expression a projection applies to and the
/// projection, when it ends in one this module computes.
fn split_projection(observed: &str) -> Option<(&str, Projection)> {
    if let Some(base) = observed.strip_suffix(".length") {
        return Some((base, Projection::Length));
    }
    if let Some(rest) = observed.strip_suffix(']') {
        let (base, index) = rest.rsplit_once('[')?;
        let index = index.trim();
        return (!index.is_empty() && index.chars().all(|c| c.is_ascii_digit()))
            .then(|| index.parse::<i64>().ok())
            .flatten()
            .map(|index| (base, Projection::Index(index)));
    }
    if let Some(rest) = observed.strip_suffix(')') {
        if let Some((base, index)) = rest.rsplit_once(".at(") {
            let index = index.trim();
            let digits = index.strip_prefix('-').unwrap_or(index);
            return (!digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()))
                .then(|| index.parse::<i64>().ok())
                .flatten()
                .map(|index| (base, Projection::Index(index)));
        }
        let (base, needle) = rest.rsplit_once(".includes(")?;
        return scalar(needle).map(|needle| (base, Projection::Includes(needle)));
    }
    None
}

fn project(literal: &Literal, projection: &Projection) -> Option<Value> {
    match (projection, literal) {
        (Projection::Length, Literal::Scalar(Value::Str(text))) => count_value(text.len()),
        (Projection::Length, Literal::Array(elements)) => count_value(elements.len()),
        (Projection::Index(index), Literal::Array(elements)) => Some(
            resolve_index(*index, elements.len())
                .and_then(|at| elements.get(at).cloned())
                .unwrap_or(Value::Undefined),
        ),
        (Projection::Index(index), Literal::Scalar(Value::Str(text))) => Some(
            resolve_index(*index, text.len())
                .and_then(|at| text.get(at..=at))
                .map_or(Value::Undefined, |unit| Value::Str(unit.to_string())),
        ),
        (Projection::Includes(needle), Literal::Array(elements)) => {
            Some(Value::Bool(elements.contains(needle)))
        }
        (Projection::Includes(Value::Str(needle)), Literal::Scalar(Value::Str(text))) => {
            Some(Value::Bool(text.contains(needle.as_str())))
        }
        (Projection::Equals { literal, loose }, Literal::Scalar(value)) => {
            // Loose equality across types coerces; that is not computed here.
            (!loose || std::mem::discriminant(value) == std::mem::discriminant(literal))
                .then(|| Value::Bool(value == literal))
        }
        _ => None,
    }
}

/// The element position `index` names in a sequence of `len` elements; a
/// negative index counts from the end. `None` when it is out of range.
fn resolve_index(index: i64, len: usize) -> Option<usize> {
    let len = i64::try_from(len).ok()?;
    let at = if index < 0 { len + index } else { index };
    (0..len)
        .contains(&at)
        .then(|| usize::try_from(at).ok())
        .flatten()
}
