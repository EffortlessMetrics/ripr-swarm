//! #17875: an assertion that calls another type's method of the owner's name.
//!
//! `Meta::discount` changed. A test calls `m.discount(5)` on a `Meta`, drops
//! the result, and asserts `assert_eq!(f.discount(100), 100)` where `f` is a
//! `Flag`, a different type with its own `discount`. The assertion spells
//! the owner's name, so the name-based match read it as observing the
//! owner, although it runs `Flag::discount` and passes whichever way
//! `Meta::discount` goes.
//!
//! This module answers one narrow question about one assertion: is every
//! call of the owner's name in it a method call whose receiver the test
//! built as a value of another workspace type that declares its own inherent
//! method of that name, and can none of those methods run the owner? Only a
//! positive reading withdraws the match. A receiver whose type is not
//! established, a path call, a trait method, a type without its own method
//! (it may reach the owner through `Deref`) and a method that calls anything
//! with a name path to the owner all keep the existing reading.
//!
//! #20159 adds one more receiver: a number the test wrote (`5u32`, or a local
//! bound once to a number literal) whose primitive defines the method itself,
//! in an assertion made only of such numbers.

use super::super::rust_index::{RustIndex, TestSummary};
use super::helper_transfer::{impl_self_type, receiver_expression};
use super::owner_pin::{OwnerPinSyntax, receiver_test_key};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::{FunctionContainer, FunctionSummary, OracleFact};
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasAttrs, HasName},
};

#[cfg(test)]
std::thread_local! {
    static METHOD_TYPE_VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Whether `assertion_text` reads only other types' same-named methods.
/// `reaches_owner` answers whether a function name has a name path to the
/// owner.
///
/// Two readers establish the other type. The owner-pin receiver reader types
/// each receiver of `assertion_text` (the assertion with its local
/// initializers written in, so `let got = f.discount(100);
/// assert_eq!(got, 100);` is read too). The reach reader
/// ([`assertion_calls_bind_other_type`]) reads the assertion as written and
/// carries every authority a receiver relation has: a crate-qualified
/// constructor (`mk::Flag::new(1)`), a workspace member's own tests and a
/// test of another package.
pub(in crate::analysis) fn assertion_reads_other_receiver_method(
    index: &RustIndex,
    test: &TestSummary,
    owner: &FunctionSummary,
    assertion: &OracleFact,
    assertion_text: &str,
    reaches_owner: &dyn Fn(&str) -> bool,
    syntax: &OwnerPinSyntax,
) -> bool {
    if !matches!(owner.item.container, FunctionContainer::Inherent { .. }) {
        return false;
    }
    let Some(owner_type) = impl_self_type(owner) else {
        return false;
    };
    if assertion_calls_bind_other_type(
        index,
        test,
        owner,
        &owner_type,
        assertion,
        reaches_owner,
        syntax,
    ) {
        return true;
    }
    let masked = mask_comments_and_strings(assertion_text);
    let name = owner.name.as_str();
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    let number_scope = std::cell::OnceCell::new();
    let number_only = std::cell::OnceCell::new();
    let mut calls = 0usize;
    for (at, _) in masked.match_indices(name) {
        if masked[..at].chars().next_back().is_some_and(is_word)
            || masked[at + name.len()..]
                .chars()
                .next()
                .is_some_and(is_word)
        {
            continue;
        }
        // Every mention must be a plain method call `<receiver>.name(`.
        let before = masked[..at].trim_end();
        let Some(dot) = before.strip_suffix('.').map(str::len) else {
            return false;
        };
        if !masked[at + name.len()..].trim_start().starts_with('(') {
            return false;
        }
        let Some(receiver) = receiver_expression(&masked, dot) else {
            return false;
        };
        let Some(other) = other_type_method(index, test, owner, &owner_type, &receiver, syntax)
        else {
            // #20159: a receiver the test wrote as a primitive number runs
            // that primitive's own method, which wins over any trait's.
            // The names are read in the test function, so the assertion
            // must be written there: one lent by a helper names the
            // helper's own parameters and locals.
            if !assertion_is_written_in_test(test, assertion) {
                return false;
            }
            let lets = number_scope.get_or_init(|| SoleLets::of_test(test));
            if primitive_receiver(lets, &receiver)
                .is_some_and(|primitive| primitive_defines_method(primitive, name))
                && *number_only.get_or_init(|| assertion_reads_only_numbers(lets, &masked, name))
            {
                calls += 1;
                continue;
            }
            return false;
        };
        if method_may_run_owner(other, name, reaches_owner) {
            return false;
        }
        calls += 1;
    }
    calls > 0
}

/// Whether every call of the owner's name in `assertion` is a method call
/// that the receiver relation binds to one other workspace type's own
/// inherent method, which cannot run the owner. The relation is the one
/// `ripr check` uses to credit a direct owner call, asked here for the other
/// type; it answers for all calls of the name in the assertion at once, so
/// an assertion that also calls the owner binds nothing.
fn assertion_calls_bind_other_type(
    index: &RustIndex,
    test: &TestSummary,
    owner: &FunctionSummary,
    owner_type: &str,
    assertion: &OracleFact,
    reaches_owner: &dyn Fn(&str) -> bool,
    syntax: &OwnerPinSyntax,
) -> bool {
    let resolve = || {
        assertion_calls_bind_other_type_uncached(
            index,
            test,
            owner,
            owner_type,
            assertion,
            reaches_owner,
            syntax,
        )
    };
    let Some(test_key) = receiver_test_key(index, test) else {
        return resolve();
    };
    let bind_key = (
        owner.id.0.to_string(),
        test_key,
        assertion.line,
        assertion.text.clone(),
    );
    if let Some(known) = syntax.other_receiver_bind_other.borrow().get(&bind_key) {
        return *known;
    }
    let verdict = resolve();
    syntax
        .other_receiver_bind_other
        .borrow_mut()
        .insert(bind_key, verdict);
    verdict
}

fn assertion_calls_bind_other_type_uncached(
    index: &RustIndex,
    test: &TestSummary,
    owner: &FunctionSummary,
    owner_type: &str,
    assertion: &OracleFact,
    reaches_owner: &dyn Fn(&str) -> bool,
    syntax: &OwnerPinSyntax,
) -> bool {
    let masked = mask_comments_and_strings(&assertion.text);
    let name = owner.name.as_str();
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    let mut calls = 0usize;
    let mut single_receiver = None::<String>;
    for (at, _) in masked.match_indices(name) {
        if masked[..at].chars().next_back().is_some_and(is_word)
            || masked[at + name.len()..]
                .chars()
                .next()
                .is_some_and(is_word)
        {
            continue;
        }
        let before = masked[..at].trim_end();
        let Some(dot) = before.strip_suffix('.').map(str::len) else {
            return false;
        };
        if !masked[at + name.len()..].trim_start().starts_with('(') {
            return false;
        }
        calls += 1;
        if calls == 1 {
            single_receiver = receiver_expression(&masked, dot);
        } else {
            single_receiver = None;
        }
    }
    if calls == 0 {
        return false;
    }
    let functions = index.functions();
    let positions_by_type = inherent_other_type_positions_by_type(syntax, owner, index);
    let candidate_admits = |candidate: &FunctionSummary| {
        impl_self_type(candidate).is_some_and(|candidate_type| {
            candidate_type != owner_type
                && sole_method_of_type(index, candidate, &candidate_type, syntax)
                && !method_may_run_owner(candidate, name, reaches_owner)
                && super::owner_pin::workspace_type_name_count(&candidate_type, index) == 1
                && assertion_inherent_owner_calls_resolve_memo(
                    syntax, test, assertion, candidate, index,
                )
        })
    };
    let owner_scope = super::owner_pin::OwnerScope::new(&owner.name, owner.start_line, &owner.file);
    if calls == 1
        && let Some(receiver) = single_receiver.as_deref()
        && let Some(type_name) =
            super::owner_pin::test_receiver_named_type(test, receiver, owner_scope, index, syntax)
    {
        if type_name == owner_type {
            return false;
        }
        if let Some(&position) = positions_by_type.get(&type_name)
            && let Some(candidate) = functions.get(position)
        {
            return candidate_admits(candidate);
        }
    }
    positions_by_type
        .values()
        .any(|&position| functions.get(position).is_some_and(candidate_admits))
}

fn inherent_other_type_positions_by_type(
    syntax: &OwnerPinSyntax,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> std::sync::Arc<std::collections::BTreeMap<String, usize>> {
    let key = (owner.id.0.to_string(), owner.name.clone());
    syntax.inherent_candidates_by_type.get_or_build(&key, || {
        let functions = index.functions();
        let mut map = std::collections::BTreeMap::new();
        for &position in index
            .call_identity_memos
            .function_positions_named(index, &owner.name)
        {
            let Some(candidate) = functions.get(position) else {
                continue;
            };
            if candidate.id == owner.id
                || !candidate.item.has_self_param
                || !matches!(candidate.item.container, FunctionContainer::Inherent { .. })
            {
                continue;
            }
            if let Some(type_name) = impl_self_type(candidate) {
                map.entry(type_name).or_insert(position);
            }
        }
        map
    })
}

fn assertion_inherent_owner_calls_resolve_memo(
    syntax: &OwnerPinSyntax,
    test: &TestSummary,
    assertion: &OracleFact,
    candidate: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    let resolve = || {
        super::related_tests::assertion_inherent_owner_calls_resolve(
            test, assertion, candidate, index, syntax,
        )
    };
    let Some(test_key) = receiver_test_key(index, test) else {
        return resolve();
    };
    let key = (
        candidate.id.0.to_string(),
        test_key,
        assertion.line,
        assertion.text.clone(),
    );
    if let Some(known) = syntax.inherent_owner_calls_resolve.borrow().get(&key) {
        return *known;
    }
    let verdict = resolve();
    syntax
        .inherent_owner_calls_resolve
        .borrow_mut()
        .insert(key, verdict);
    verdict
}

/// The one inherent method named like the owner on the workspace type the
/// test built `receiver` as, when that type is established and is not the
/// owner's.
fn other_type_method<'a>(
    index: &'a RustIndex,
    test: &TestSummary,
    owner: &FunctionSummary,
    owner_type: &str,
    receiver: &str,
    syntax: &OwnerPinSyntax,
) -> Option<&'a FunctionSummary> {
    let functions = index.functions();
    let positions_by_type = inherent_other_type_positions_by_type(syntax, owner, index);
    let owner_scope = super::owner_pin::OwnerScope::new(&owner.name, owner.start_line, &owner.file);
    if let Some(resolved) =
        super::owner_pin::test_receiver_named_type(test, receiver, owner_scope, index, syntax)
    {
        if resolved == owner_type {
            return None;
        }
        return positions_by_type
            .get(&resolved)
            .and_then(|&position| functions.get(position))
            .and_then(|candidate| {
                sole_method_of_type(index, candidate, &resolved, syntax).then_some(candidate)
            });
    }
    positions_by_type.values().find_map(|&position| {
        let candidate = functions.get(position)?;
        let candidate_type = impl_self_type(candidate)?;
        if candidate_type == owner_type {
            return None;
        }
        let scope = super::owner_pin::OwnerScope::new(
            &candidate.name,
            candidate.start_line,
            &candidate.file,
        );
        super::owner_pin::test_receiver_named_type(test, receiver, scope, index, syntax)
            .filter(|named| named == &candidate_type)
            .and_then(|_| {
                sole_method_of_type(index, candidate, &candidate_type, syntax).then_some(candidate)
            })
    })
}

/// The primitive number types a receiver can be read as.
const PRIMITIVES: &[&str] = &[
    "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize", "f32",
    "f64",
];

/// The primitive a suffixed number literal states (`5u32`, `1_000i64`,
/// `2.5f32`), a leading minus aside.
fn suffixed_literal(text: &str) -> Option<&'static str> {
    let text = text.trim();
    let text = text.strip_prefix('-').unwrap_or(text).trim_start();
    let primitive = PRIMITIVES
        .iter()
        .find(|primitive| text.ends_with(**primitive))?;
    let digits = text.strip_suffix(primitive)?;
    let digits = digits.strip_suffix('_').unwrap_or(digits);
    let mut characters = digits.chars();
    (characters
        .next()
        .is_some_and(|first| first.is_ascii_digit())
        && characters.all(|ch| ch.is_ascii_digit() || ch == '_' || ch == '.'))
    .then_some(*primitive)
}

/// #20159: the primitive number type the test wrote `receiver` as. Either a
/// suffixed literal, or a plain name that the test function binds exactly
/// once, by an immutable `let name` whose initializer is a number literal
/// that is suffixed or ascribed the primitive. A name bound anywhere else in the
/// test (a second `let`, a parameter, a pattern, a loop variable), a local
/// macro and anything that does not parse answer `None`.
fn primitive_receiver(lets: &SoleLets, receiver: &str) -> Option<&'static str> {
    if let Some(primitive) = suffixed_literal(receiver) {
        return Some(primitive);
    }
    let (ascription, initializer) = lets.get(receiver.trim())?;
    // The value is a number literal either way, so the local cannot carry
    // the owner's result under a primitive ascription.
    match ascription {
        Some(written) => {
            let primitive = PRIMITIVES
                .iter()
                .find(|primitive| **primitive == written.trim())
                .copied()?;
            // The literal's own kind matches the ascription, so the name
            // written there cannot be an alias of another kind of type.
            let float = matches!(primitive, "f32" | "f64");
            (suffixed_literal(initializer).is_none_or(|suffix| suffix == primitive)
                && plain_number(initializer)
                && (initializer.contains('.') == float || suffixed_literal(initializer).is_some()))
            .then_some(primitive)
        }
        None => suffixed_literal(initializer),
    }
}

/// Whether `assertion` sits in the test function's own text: its line is
/// inside the test's span and that line of the body holds the assertion's
/// first line. A helper's assertion is outside the span, or, from another
/// file, does not match the test's text there.
fn assertion_is_written_in_test(test: &TestSummary, assertion: &OracleFact) -> bool {
    if !(test.start_line..=test.end_line).contains(&assertion.line) {
        return false;
    }
    let Some(first) = assertion.text.lines().next().map(str::trim) else {
        return false;
    };
    !first.is_empty()
        && test
            .body
            .lines()
            .nth(assertion.line - test.start_line)
            .is_some_and(|line| line.contains(first))
}

/// The locals of one test whose single `let name [: T] = ..;` is the only
/// thing the name can mean anywhere in the test, each with its type
/// ascription and initializer text. Read once per assertion.
///
/// The test text must be one function with nothing in it that can give a
/// name another meaning out of the binding scan's sight: no nested item (a
/// `use` in an inner block renames a local there; a `static`, `const` or
/// `fn` does too), no macro call but a standard assertion (a macro can bind
/// or import a name), no macro declaration and no raw identifier. A local
/// then qualifies when its name is declared exactly once in the function, by
/// an immutable, by-value, unattributed `let` without `else` that is a direct
/// statement of the function body and the name's first mention.
struct SoleLets {
    lets: std::collections::BTreeMap<String, (Option<String>, String)>,
    /// Whether each local's initializer reads only numbers, per owner name
    /// asked once: a long assertion mentions one local many times.
    number_only: std::cell::RefCell<std::collections::BTreeMap<String, bool>>,
}

impl SoleLets {
    fn get(&self, name: &str) -> Option<(&Option<String>, &str)> {
        self.lets
            .get(name)
            .map(|(ascription, initializer)| (ascription, initializer.as_str()))
    }

    /// Whether `word` is a local here whose initializer holds only number
    /// literals, number locals and `.name(` calls. One owner name is asked
    /// per `SoleLets`, so the word alone keys the memo.
    fn initializer_reads_only_numbers(&self, word: &str, name: &str) -> bool {
        if let Some(known) = self.number_only.borrow().get(word) {
            return *known;
        }
        let verdict = self.get(word).is_some_and(|(_, initializer)| {
            let initializer = mask_comments_and_strings(initializer);
            reads_only_numbers(self, &initializer, name, false)
        });
        self.number_only
            .borrow_mut()
            .insert(word.to_string(), verdict);
        verdict
    }

    fn of_test(test: &TestSummary) -> Self {
        Self {
            lets: Self::read(test).unwrap_or_default(),
            number_only: std::cell::RefCell::default(),
        }
    }

    fn read(
        test: &TestSummary,
    ) -> Option<std::collections::BTreeMap<String, (Option<String>, String)>> {
        if test.body.contains("macro_rules") || test.body.contains("r#") || !test.body.is_ascii() {
            return None;
        }
        let parse = crate::analysis::syntax::parse_clean_source_file_memoized(&test.body)?;
        let root = parse.tree();
        let mut items = 0usize;
        for node in root.syntax().descendants() {
            if let Some(call) = ast::MacroCall::cast(node.clone()) {
                let standard = call.path().is_some_and(|path| {
                    STANDARD_ASSERTIONS.contains(&path.syntax().text().to_string().as_str())
                });
                if !standard {
                    return None;
                }
            } else if ast::Item::can_cast(node.kind()) {
                items += 1;
            }
        }
        if items != 1 {
            return None;
        }
        let function = root.syntax().children().find_map(ast::Fn::cast)?;
        let mut declared = std::collections::BTreeMap::<String, usize>::new();
        for name in root.syntax().descendants().filter_map(ast::Name::cast) {
            *declared.entry(name.text().to_string()).or_default() += 1;
        }
        let masked_body = mask_comments_and_strings(&test.body);
        let is_word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
        // The start of the first whole-word mention of each word.
        let mut first_mention = std::collections::BTreeMap::<&str, usize>::new();
        let bytes = masked_body.as_bytes();
        let mut start = 0;
        while start < bytes.len() {
            if !is_word(bytes[start]) {
                start += 1;
                continue;
            }
            let mut end = start;
            while end < bytes.len() && is_word(bytes[end]) {
                end += 1;
            }
            first_mention
                .entry(&masked_body[start..end])
                .or_insert(start);
            start = end;
        }
        let mut lets = std::collections::BTreeMap::new();
        for statement in function.body()?.statements() {
            let ast::Stmt::LetStmt(statement) = statement else {
                continue;
            };
            let Some(ast::Pat::IdentPat(pattern)) = statement.pat() else {
                continue;
            };
            let Some(name) = pattern.name() else {
                continue;
            };
            let name = name.text().to_string();
            if statement.let_else().is_some()
                || statement.attrs().next().is_some()
                || pattern.ref_token().is_some()
                || pattern.mut_token().is_some()
                || pattern.pat().is_some()
                || declared.get(&name) != Some(&1)
                || first_mention.get(name.as_str())
                    != Some(&usize::from(pattern.syntax().text_range().start()))
            {
                continue;
            }
            let Some(initializer) = statement.initializer() else {
                continue;
            };
            lets.insert(
                name,
                (
                    statement.ty().map(|ty| ty.syntax().text().to_string()),
                    initializer.syntax().text().to_string(),
                ),
            );
        }
        Some(lets)
    }
}

const STANDARD_ASSERTIONS: &[&str] = &[
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
];

/// Whether `text` is one decimal number literal, suffixed or not, with an
/// optional leading minus.
fn plain_number(text: &str) -> bool {
    let text = text.trim();
    let text = text.strip_prefix('-').unwrap_or(text).trim_start();
    let digits = PRIMITIVES
        .iter()
        .find_map(|primitive| text.strip_suffix(primitive))
        .unwrap_or(text);
    let mut characters = digits.chars();
    characters
        .next()
        .is_some_and(|first| first.is_ascii_digit())
        && characters.all(|ch| ch.is_ascii_digit() || ch == '_' || ch == '.')
}

/// Methods every primitive integer type defines inherently. An inherent
/// method is chosen before any trait method, so no workspace or external
/// trait can be what `<integer>.name(..)` runs.
const INTEGER_METHODS: &[&str] = &[
    "wrapping_add",
    "wrapping_sub",
    "wrapping_mul",
    "wrapping_div",
    "wrapping_rem",
    "wrapping_neg",
    "wrapping_shl",
    "wrapping_shr",
    "wrapping_pow",
    "checked_add",
    "checked_sub",
    "checked_mul",
    "checked_div",
    "checked_rem",
    "checked_neg",
    "checked_shl",
    "checked_shr",
    "checked_pow",
    "saturating_add",
    "saturating_sub",
    "saturating_mul",
    "saturating_pow",
    "overflowing_add",
    "overflowing_sub",
    "overflowing_mul",
    "overflowing_neg",
    "overflowing_shl",
    "overflowing_shr",
    "overflowing_pow",
    "pow",
    "count_ones",
    "count_zeros",
    "leading_zeros",
    "trailing_zeros",
    "leading_ones",
    "trailing_ones",
    "rotate_left",
    "rotate_right",
    "swap_bytes",
    "reverse_bits",
    "to_be",
    "to_le",
    "to_be_bytes",
    "to_le_bytes",
    "to_ne_bytes",
    "div_euclid",
    "rem_euclid",
    "abs_diff",
];

/// Methods both float types define inherently, in `core`, taking `self` by
/// value (a by-reference inherent method loses to a by-value trait method).
const FLOAT_METHODS: &[&str] = &[
    "min",
    "max",
    "clamp",
    "is_nan",
    "is_finite",
    "is_infinite",
    "to_bits",
];

/// Whether `primitive` itself defines a method `name`.
fn primitive_defines_method(primitive: &str, name: &str) -> bool {
    if matches!(primitive, "f32" | "f64") {
        FLOAT_METHODS.contains(&name)
    } else {
        INTEGER_METHODS.contains(&name)
    }
}

/// #20159: whether the masked assertion (its local initializers written in)
/// is made of nothing but number literals, locals the test wrote as number
/// literals, calls of `name` and punctuation, under a standard assertion
/// macro. Any other word (a local that may hold the owner's result, a helper
/// or closure call, a path, a nested macro, a block) answers `false`, so an
/// owner result reaching the number method as an argument keeps the earlier
/// reading.
fn assertion_reads_only_numbers(lets: &SoleLets, masked: &str, name: &str) -> bool {
    let text = masked.trim_start();
    let Some((macro_name, rest)) = text.split_once('!') else {
        return false;
    };
    STANDARD_ASSERTIONS.contains(&macro_name.trim()) && reads_only_numbers(lets, rest, name, true)
}

/// Whether `text` holds only number literals, number locals, method calls
/// `.name(` and punctuation. With `result_locals`, a word may also be a local
/// bound once to an initializer of that same kind (`let got =
/// b.wrapping_add(5);`), read one step deep and no further.
fn reads_only_numbers(lets: &SoleLets, text: &str, name: &str, result_locals: bool) -> bool {
    // `!=` is the one bang a number comparison spells. A non-ASCII name
    // would not split into whole words below.
    if !text.is_ascii()
        || text.replace("!=", "").contains(['{', '#', '|', '!'])
        || text.contains("::")
        || text.contains("=>")
    {
        return false;
    }
    let is_word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let bytes = text.as_bytes();
    let mut start = 0;
    while start < bytes.len() {
        if !is_word(bytes[start]) {
            start += 1;
            continue;
        }
        let mut end = start;
        while end < bytes.len() && is_word(bytes[end]) {
            end += 1;
        }
        let word = &text[start..end];
        // `0..name(5)` is a range over a free call, not a method call.
        let before = text[..start].trim_end();
        let method = before.ends_with('.') && !before.ends_with("..");
        let ranged = before.ends_with("..");
        let called = text[end..].trim_start().starts_with('(');
        let admitted = if bytes[start].is_ascii_digit() {
            // A literal, or a tuple index on one; never a call.
            !called
        } else if word == name {
            method && called
        } else {
            !method
                && !called
                && !ranged
                && (primitive_receiver(lets, word).is_some()
                    || (result_locals && lets.initializer_reads_only_numbers(word, name)))
        };
        if !admitted {
            return false;
        }
        start = end;
    }
    true
}

/// Whether `candidate` is the only function named like it in an `impl` of
/// `type_name`, inherent or trait: a second one makes the dispatch unread.
fn sole_method_of_type(
    index: &RustIndex,
    candidate: &FunctionSummary,
    type_name: &str,
    syntax: &OwnerPinSyntax,
) -> bool {
    let counts = syntax.method_type_counts.get_or_build(&candidate.name, || {
        let functions = index.functions();
        let mut counts = std::collections::BTreeMap::new();
        for function in index
            .call_identity_memos
            .function_positions_named(index, &candidate.name)
            .iter()
            .filter_map(|&position| functions.get(position))
        {
            #[cfg(test)]
            METHOD_TYPE_VISITS.with(|visits| visits.set(visits.get() + 1));
            if let Some(name) = impl_self_type(function) {
                *counts.entry(name).or_default() += 1;
            }
        }
        counts
    });
    counts.get(type_name) == Some(&1)
}

/// Whether the body of `method` calls the owner's name again or any function
/// with a name path to the owner, or holds a macro whose expansion is not
/// read. Its own signature is not a call.
fn method_may_run_owner(
    method: &FunctionSummary,
    owner_name: &str,
    reaches_owner: &dyn Fn(&str) -> bool,
) -> bool {
    let masked = mask_comments_and_strings(&method.body);
    let Some(open) = masked.find('{') else {
        return true;
    };
    let block = &masked[open..];
    block.contains('!')
        || super::reveal::called_names(block)
            .iter()
            .any(|called| called == owner_name || reaches_owner(called))
}

#[cfg(test)]
mod tests;
