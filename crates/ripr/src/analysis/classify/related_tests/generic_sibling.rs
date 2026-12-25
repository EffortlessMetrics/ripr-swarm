//! Sibling impls of one generic trait on one type (#14074).
//!
//! `impl From<u32> for Cents` and `impl From<&str> for Cents` share a self
//! type and a method name, so a relation that resolves a call by self type
//! alone credits `Cents::from(2u32)` to both. The trait argument is what
//! selects the impl, and for these traits it is the type of the call's first
//! non-`self` argument.
//!
//! This reading only refuses, and only on positive evidence: every call of the
//! name in the test passes an argument whose type is written in the test
//! (a suffixed literal, a string literal, an annotated or literal-initialised
//! `let`, a struct, tuple-struct or variant literal) and that type is a
//! sibling's trait argument, not the owner's. A literal whose type is left to
//! inference still has a kind: an unsuffixed integer is some integer type and
//! `2.0` some float, never `&str`, so it refuses an owner whose argument is a
//! primitive outside that kind when a sibling's argument is inside it. An
//! owner argument that is not a primitive may be an alias of one and is left
//! alone. The same holds for a `let` binding initialised by such a literal
//! (#14074).
//! Anything else whose type would need inference keeps the relation the caller
//! already had, so an unreadable call never turns into a new gap.

use super::{
    FunctionContainer, FunctionSummary, RustIndex, TestSummary, compact_impl_type_name,
    first_argument_has_type, first_argument_span, ident_boundary, is_ident_byte,
    live_let_statement_before, mask_comments_and_strings, receiver_binding_shadowed_at,
    skip_ws_if_paren, suffixed_numeric_literal_type,
};
use crate::analysis::classify::transitive_reach::IMPLICIT_DISPATCH_METHODS;
use crate::analysis::syntax::fn_signature::{OwnerContainer, owner_signature_at_line};

/// Whether every call of `owner`'s name in `test` provably selects a sibling
/// impl of the same generic trait on the same type, so none of them can run
/// `owner`. `false` whenever any part of that is not established.
pub(super) fn every_call_selects_generic_sibling(
    test: &TestSummary,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    let FunctionContainer::TraitImpl {
        trait_path,
        self_ty,
        ..
    } = &owner.item.container
    else {
        return false;
    };
    let Some(owner_argument) = sole_trait_argument(trait_path) else {
        return false;
    };
    let Some(owner_head) = selecting_type_head(owner_argument) else {
        return false;
    };
    let (Some(trait_base), Some(self_base)) = (
        compact_impl_type_name(trait_path),
        compact_impl_type_name(self_ty),
    ) else {
        return false;
    };
    let sibling_heads = sibling_argument_heads(owner, index, &trait_base, &self_base);
    // A sibling that reads as the owner's own argument (`From<Foo>` beside
    // `From<&Foo>`) is told apart only by a reference this reading drops.
    if sibling_heads.is_empty() || sibling_heads.contains(&owner_head) {
        return false;
    }
    let masked = mask_comments_and_strings(&test.body);
    // An unqualified primitive name is the primitive unless the owner's file
    // declares or imports an item of that name (`use aliases::u8;`).
    let owner_is_primitive = PRIMITIVE_TYPES.contains(&owner_head.as_str())
        && !owner_argument.contains("::")
        && index.files().get(&owner.file).is_some_and(|file| {
            !file_rebinds_name(file.data().source.as_ref(), &owner_head, owner.start_line)
        });
    if has_unnamed_route(owner.name.as_str(), &masked)
        || !every_site_passes_sibling_type(
            test,
            owner,
            &masked,
            &owner_head,
            owner_is_primitive,
            &sibling_heads,
            owner_argument.starts_with('&'),
        )
    {
        return false;
    }
    // Last, because it parses the owner's file: the owner's first non-`self`
    // parameter must be the trait argument itself, in an impl and a function
    // that declare no type generics, so the argument's type is the selector.
    owner_first_parameter_head(owner, index).is_some_and(|head| head == owner_head)
}

/// The single generic argument of a trait path (`From<&str>` → `&str`).
/// `None` for a plain trait, two or more arguments, or an associated-type
/// binding.
fn sole_trait_argument(trait_path: &str) -> Option<&str> {
    let open = trait_path.find('<')?;
    let inner = trait_path[open + 1..].trim_end().strip_suffix('>')?;
    let mut depth = 0usize;
    for byte in inner.bytes() {
        match byte {
            b'<' | b'(' | b'[' => depth += 1,
            b'>' | b')' | b']' => depth = depth.checked_sub(1)?,
            b',' | b'=' if depth == 0 => return None,
            _ => {}
        }
    }
    Some(inner.trim())
}

/// The last path segment of a type written as a plain path, with one leading
/// reference (and its lifetime and `mut`) dropped: `&'a str` → `str`,
/// `units::Meters` → `Meters`. `None` for anything with generic arguments,
/// a tuple, a slice, a pointer, `dyn`/`impl`, or a second reference: those
/// have no single head a call-site argument could be compared with.
fn selecting_type_head(ty: &str) -> Option<String> {
    let mut ty = ty.trim();
    if let Some(rest) = ty.strip_prefix('&') {
        ty = rest.trim_start();
        if let Some(rest) = ty.strip_prefix('\'') {
            let lifetime_end = rest
                .bytes()
                .position(|byte| !is_ident_byte(byte))
                .unwrap_or(rest.len());
            ty = rest[lifetime_end..].trim_start();
        }
        if let Some(rest) = ty.strip_prefix("mut ") {
            ty = rest.trim_start();
        }
    }
    let head = ty.rsplit("::").next()?;
    let plain_path = ty
        .split("::")
        .all(|segment| !segment.is_empty() && segment.bytes().all(is_ident_byte));
    plain_path.then(|| head.to_string())
}

/// Trait-argument heads of the other impls of `trait_base` on `self_base`
/// in the owner's file that define the owner's method. An impl in another
/// file may be on another type of the same name, and one whose argument has
/// no plain head contributes nothing: no call-site type can be matched
/// against it.
fn sibling_argument_heads(
    owner: &FunctionSummary,
    index: &RustIndex,
    trait_base: &str,
    self_base: &str,
) -> Vec<String> {
    let mut heads = Vec::new();
    let files = index.files();
    let Some(file) = files.get(&owner.file) else {
        return heads;
    };
    for function in file.functions.iter() {
        if function.name != owner.name || function.id == owner.id {
            continue;
        }
        let FunctionContainer::TraitImpl {
            trait_path,
            self_ty,
            ..
        } = &function.item.container
        else {
            continue;
        };
        if compact_impl_type_name(trait_path).as_deref() != Some(trait_base)
            || compact_impl_type_name(self_ty).as_deref() != Some(self_base)
        {
            continue;
        }
        if let Some(head) = sole_trait_argument(trait_path).and_then(selecting_type_head)
            && !heads.contains(&head)
        {
            heads.push(head);
        }
    }
    heads
}

/// Whether the test may run the owner without naming it. A method the
/// language or the standard library calls through syntax is left to the
/// readings that own that syntax; `from` and `try_from` are also reached by
/// `into`/`try_into`, and `from` by `?`. A binary operator method (and its
/// `_assign` form) is reached only through its operator token, or `sum` /
/// `product` for `add` / `mul`, so a test with none of those runs it only by
/// name. Any occurrence of the token counts, even a negative literal or a
/// reference, so the reading stays conservative.
fn has_unnamed_route(name: &str, masked: &str) -> bool {
    let names_word = |word: &str| {
        masked
            .match_indices(word)
            .any(|(at, matched)| ident_boundary(masked, at, at + matched.len()))
    };
    let operator = name.strip_suffix("_assign").unwrap_or(name);
    if let Some((token, words)) = binary_operator_route(operator) {
        return masked.contains(token) || words.iter().any(|word| names_word(word));
    }
    match name {
        "from" => names_word("into") || masked.contains('?'),
        "try_from" => names_word("try_into"),
        _ => IMPLICIT_DISPATCH_METHODS.contains(&name),
    }
}

/// The operator token of a binary operator trait method, and the standard
/// library methods that reach it by name-free dispatch.
fn binary_operator_route(name: &str) -> Option<(&'static str, &'static [&'static str])> {
    Some(match name {
        "add" => ("+", &["sum"]),
        "sub" => ("-", &[]),
        "mul" => ("*", &["product"]),
        "div" => ("/", &[]),
        "rem" => ("%", &[]),
        "bitand" => ("&", &[]),
        "bitor" => ("|", &[]),
        "bitxor" => ("^", &[]),
        "shl" => ("<<", &[]),
        "shr" => (">>", &[]),
        _ => return None,
    })
}

/// Whether the test names the owner's method at least once and every mention
/// is a call, in the spelling whose first argument is the selecting one,
/// passing a value typed as one of `sibling_heads`. A method with `self` is
/// read at `value.name(arg)` only (`Trait::name(value, arg)` puts the
/// receiver first); an associated function at `Path::name(arg)` only. A
/// mention that is not a call (`map(Cents::from)`), a turbofish, or the other
/// spelling is not read, so the answer is `false`.
///
/// `owner_takes_reference`: the owner's parameter is a reference, which a
/// borrowed argument of another type can reach by deref coercion
/// (`&String` for `&str`), so a borrowed argument is not read either.
fn every_site_passes_sibling_type(
    test: &TestSummary,
    owner: &FunctionSummary,
    masked: &str,
    owner_head: &str,
    owner_is_primitive: bool,
    sibling_heads: &[String],
    owner_takes_reference: bool,
) -> bool {
    let name = owner.name.as_str();
    let bytes = masked.as_bytes();
    let mut sites = 0usize;
    for (at, matched) in masked.match_indices(name) {
        let after = at + matched.len();
        if !ident_boundary(masked, at, after) {
            continue;
        }
        let before = masked[..at].trim_end();
        // A nested `fn` of this name rebinds it for the rest of the body.
        if before.ends_with("fn") && ident_boundary(before, before.len() - 2, before.len()) {
            return false;
        }
        if !skip_ws_if_paren(masked, after) {
            return false;
        }
        let method_site = at > 0 && bytes[at - 1] == b'.';
        if method_site != owner.item.has_self_param {
            return false;
        }
        if owner_takes_reference
            && first_argument_span(masked, after)
                .and_then(|(start, end)| masked.get(start..end))
                .is_none_or(|argument| argument.trim_start().starts_with('&'))
        {
            return false;
        }
        let lets_before = masked[..at].rfind(';').map_or("", |end| &masked[..=end]);
        let passes_sibling = sibling_heads.iter().any(|head| {
            first_argument_has_type(masked, after, head, lets_before, masked, &test.body, at)
        }) || (sibling_heads.iter().any(|head| head == "str")
            && first_argument_is_string_literal(masked, &test.body, after))
            || literal_kind_rules_out_owner(
                test,
                masked,
                after,
                at,
                lets_before,
                Selectors {
                    owner_head,
                    owner_is_primitive,
                    sibling_heads,
                },
            );
        if !passes_sibling {
            return false;
        }
        sites += 1;
    }
    sites > 0
}

/// The owner's and its siblings' selecting argument heads.
#[derive(Clone, Copy)]
struct Selectors<'a> {
    owner_head: &'a str,
    /// The owner's head is an unqualified primitive name that its file does
    /// not rebind.
    owner_is_primitive: bool,
    sibling_heads: &'a [String],
}

/// The kind of value a literal expression has before inference picks its
/// exact type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LiteralKind<'a> {
    /// A suffixed numeric literal names its type (`2u32`, `1.5f32`).
    Exact(&'a str),
    /// An unsuffixed integer literal is one of the integer primitives.
    Integer,
    /// An unsuffixed float literal (`2.0`, `1e3`) is `f32` or `f64`.
    Float,
    /// A plain string literal is `&'static str`.
    Str,
}

const INTEGER_TYPES: [&str; 12] = [
    "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize",
];
const FLOAT_TYPES: [&str; 2] = ["f32", "f64"];
/// Primitive names, which no alias can stand behind.
const PRIMITIVE_TYPES: [&str; 17] = [
    "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize", "f32",
    "f64", "str", "bool", "char",
];

impl LiteralKind<'_> {
    fn admits(self, head: &str) -> bool {
        match self {
            LiteralKind::Exact(ty) => ty == head,
            LiteralKind::Integer => INTEGER_TYPES.contains(&head),
            LiteralKind::Float => FLOAT_TYPES.contains(&head),
            LiteralKind::Str => head == "str",
        }
    }
}

/// The kind of an expression when it is one numeric or plain string literal,
/// optionally negated. `masked` and `raw` are the same span of the masked and
/// the original test body. `None` for anything else, including a literal
/// that is only the start of a larger expression.
fn literal_kind<'a>(masked: &'a str, raw: &str) -> Option<LiteralKind<'a>> {
    // Masking keeps byte offsets, so one trim of the original text places
    // the same span in both.
    let trimmed = raw.trim_start();
    let lead = raw.len() - trimmed.len();
    let trimmed = trimmed.trim_end();
    let trimmed = trimmed.strip_suffix(';').map_or(trimmed, str::trim_end);
    let expr = masked.get(lead..lead + trimmed.len())?;
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        // Masking blanks a literal's contents, so anything left inside the
        // span other than whitespace means the text is a larger expression.
        return expr
            .get(1..expr.len() - 1)?
            .chars()
            .all(char::is_whitespace)
            .then_some(LiteralKind::Str);
    }
    let number = expr.strip_prefix('-').map_or(expr, str::trim_start);
    if let Some(ty) = suffixed_numeric_literal_type(number) {
        return Some(LiteralKind::Exact(ty));
    }
    let bytes = number.as_bytes();
    if !bytes.first().is_some_and(u8::is_ascii_digit) {
        return None;
    }
    if let Some(digits) = number
        .strip_prefix("0x")
        .or_else(|| number.strip_prefix("0o"))
        .or_else(|| number.strip_prefix("0b"))
    {
        // Radix digits are checked loosely: `0x1f` and `0b10` are integers,
        // and anything that is not a digit or `_` is not a literal.
        return (!digits.is_empty() && digits.bytes().all(|b| b == b'_' || b.is_ascii_hexdigit()))
            .then_some(LiteralKind::Integer);
    }
    if bytes.iter().all(|&b| b == b'_' || b.is_ascii_digit()) {
        return Some(LiteralKind::Integer);
    }
    // `2.0`, `2.`, `1e3`, `1.5e-3`: digits, at most one `.`, an optional
    // exponent, and nothing that would make it a method call (`2.max(1)`).
    let (mantissa, exponent) = match number.find(['e', 'E']) {
        Some(e) => (&number[..e], Some(&number[e + 1..])),
        None => (number, None),
    };
    let mantissa_ok = mantissa.bytes().filter(|&b| b == b'.').count() <= 1
        && mantissa
            .bytes()
            .all(|b| b == b'.' || b == b'_' || b.is_ascii_digit());
    let exponent_ok = exponent.is_none_or(|exp| {
        let exp = exp.strip_prefix(['+', '-']).unwrap_or(exp);
        !exp.is_empty() && exp.bytes().all(|b| b == b'_' || b.is_ascii_digit())
    });
    let is_float = mantissa.contains('.') || exponent.is_some();
    (mantissa_ok && exponent_ok && is_float).then_some(LiteralKind::Float)
}

/// Whether the first argument of the call whose name ends at `after` is a
/// literal, or a `let` binding initialised by one with no annotation, whose
/// kind cannot be the owner's trait argument but can be a sibling's. An
/// annotated binding is read by `first_argument_has_type`; a shadowed or
/// unreadable binding is not read at all.
fn literal_kind_rules_out_owner(
    test: &TestSummary,
    masked: &str,
    after: usize,
    call_at: usize,
    lets_before: &str,
    selectors: Selectors<'_>,
) -> bool {
    let Selectors {
        owner_head,
        owner_is_primitive,
        sibling_heads,
    } = selectors;
    let Some((start, end)) = first_argument_span(masked, after) else {
        return false;
    };
    let (Some(masked_argument), Some(raw_argument)) =
        (masked.get(start..end), test.body.get(start..end))
    else {
        return false;
    };
    let argument = masked_argument.trim();
    // A digit is an identifier byte, so a bare number must not be read as a
    // binding name.
    let is_binding = argument.bytes().next().is_some_and(|b| !b.is_ascii_digit())
        && argument.bytes().all(is_ident_byte);
    let kind = if is_binding {
        if receiver_binding_shadowed_at(&test.body, argument, call_at.saturating_sub(1)) {
            return false;
        }
        let Some(statement) =
            live_let_statement_before(lets_before, masked, &test.body, argument, call_at)
        else {
            return false;
        };
        let Some(eq) = statement.find('=') else {
            return false;
        };
        if statement[..eq].contains(':') {
            return false;
        }
        // The statement is a slice of `masked`; the same bytes of the
        // original body still hold the literal's quotes.
        let offset = (statement.as_ptr() as usize).wrapping_sub(masked.as_ptr() as usize);
        // The lookup reads plain `let name` declarations only, so a later
        // destructuring `let` that binds the name hides from it.
        if masked
            .get(offset + statement.len()..call_at)
            .is_none_or(|between| let_pattern_binds(between, argument))
        {
            return false;
        }
        let initializer = offset + eq + 1..offset + statement.len();
        let (Some(masked_init), Some(raw_init)) =
            (masked.get(initializer.clone()), test.body.get(initializer))
        else {
            return false;
        };
        literal_kind(masked_init, raw_init)
    } else {
        literal_kind(masked_argument, raw_argument)
    };
    kind.is_some_and(|kind| {
        // Only a suffixed literal names one type. Any other kind could be the
        // owner's argument through an alias (`type Count = i32;` makes
        // `From<Count>` take an unsuffixed `2`), so it rules the owner out
        // only when the owner's argument is itself a primitive.
        // A qualified spelling (`aliases::u8`) is a path, not the primitive.
        let owner_is_named = matches!(kind, LiteralKind::Exact(_)) || owner_is_primitive;
        owner_is_named
            && !kind.admits(owner_head)
            && sibling_heads.iter().any(|head| kind.admits(head))
    })
}

/// Whether `source` declares an item named `name` or names it in a `use`
/// statement, so an unqualified `name` may not be the primitive. A glob
/// import whose module encloses the owner (which starts on `owner_line`,
/// 1-based) may bring in an alias of that name, so it counts too.
fn file_rebinds_name(source: &str, name: &str, owner_line: usize) -> bool {
    const DECLARING: [&str; 5] = ["type", "struct", "enum", "union", "trait"];
    let masked = mask_comments_and_strings(source);
    // The owner's whole start line: a module opened on the same line as the
    // owner (`mod m { use x::*; impl .. { fn f(..) } }`) may enclose it.
    let line_start = masked
        .split_inclusive('\n')
        .take(owner_line.saturating_sub(1))
        .map(str::len)
        .sum::<usize>();
    let line_end = masked[line_start..]
        .find('\n')
        .map_or(masked.len(), |end| line_start + end);
    if has_glob_import_enclosing(&masked, line_start..line_end) {
        return true;
    }
    masked.match_indices(name).any(|(at, found)| {
        if !ident_boundary(&masked, at, at + found.len()) {
            return false;
        }
        let before = masked[..at].trim_end();
        let previous_word_start = before
            .rfind(|c: char| !(crate::analysis::is_name_letter(c) || c == '_'))
            .map_or(0, |i| i + 1);
        if DECLARING.contains(&&before[previous_word_start..]) {
            return true;
        }
        // Inside a `use` statement: a `use` keyword after the last `;` or
        // closing brace before this mention.
        let statement_start = before.rfind([';', '}']).map_or(0, |i| i + 1);
        let statement = &before[statement_start..];
        statement
            .match_indices("use")
            .any(|(start, matched)| ident_boundary(statement, start, start + matched.len()))
    })
}

/// Whether masked source has a glob import in a block that may hold the
/// owner, whose start line spans `owner_line`: a `*` written as a path
/// segment (after `::`, `{` or `,`) in a statement with a `use` keyword after
/// the previous `;`, where the block around that `use` (or the file, at the
/// top level) overlaps the owner's line. Any overlap counts, so a module on
/// the owner's line is read as enclosing it, which keeps the direct call. A
/// glob in a sibling or nested module (a test module's `use super::*;`)
/// cannot rebind a name the owner's signature resolves. A dereference after
/// `{` or `,` that happens to share a statement with a `use` only keeps the
/// direct call, which is the conservative answer.
fn has_glob_import_enclosing(masked: &str, owner_line: std::ops::Range<usize>) -> bool {
    masked.match_indices('*').any(|(at, _)| {
        let before = masked[..at].trim_end();
        if !before.ends_with(['{', ',']) && !before.ends_with("::") {
            return false;
        }
        let statement_start = before.rfind(';').map_or(0, |i| i + 1);
        let statement = &before[statement_start..];
        statement
            .match_indices("use")
            .filter(|(start, matched)| ident_boundary(statement, *start, start + matched.len()))
            .any(|(start, _)| {
                enclosing_block(masked, statement_start + start).is_none_or(|block| {
                    block.start < owner_line.end && owner_line.start < block.end
                })
            })
    })
}

/// The byte range of the innermost `{ .. }` block around byte `at` in
/// masked source, or `None` at the top level. An unclosed block runs to the
/// end of the source.
fn enclosing_block(masked: &str, at: usize) -> Option<std::ops::Range<usize>> {
    let bytes = masked.as_bytes();
    let mut depth = 0usize;
    let open = (0..at).rev().find(|&i| match bytes[i] {
        b'}' => {
            depth += 1;
            false
        }
        b'{' if depth == 0 => true,
        b'{' => {
            depth -= 1;
            false
        }
        _ => false,
    })?;
    let mut depth = 0usize;
    let close = (open + 1..bytes.len())
        .find(|&i| match bytes[i] {
            b'{' => {
                depth += 1;
                false
            }
            b'}' if depth == 0 => true,
            b'}' => {
                depth -= 1;
                false
            }
            _ => false,
        })
        .unwrap_or(bytes.len());
    Some(open..close)
}

/// Whether any `let` in `text` binds `name` in its pattern (`let (n,) = ..`,
/// `let Pair { n, .. } = ..`, `let n = ..`).
fn let_pattern_binds(text: &str, name: &str) -> bool {
    text.match_indices("let").any(|(at, matched)| {
        let after = at + matched.len();
        if !ident_boundary(text, at, after) {
            return false;
        }
        let rest = &text[after..];
        let pattern = &rest[..rest.find(['=', ';']).unwrap_or(rest.len())];
        pattern
            .match_indices(name)
            .any(|(start, found)| ident_boundary(pattern, start, start + found.len()))
    })
}

/// Whether the first argument of the call whose name ends at `after_name` is
/// one plain string literal (`"abc"`). The masked body blanks
/// the literal's contents, so anything left between its quotes other than
/// whitespace means the argument is a larger expression.
fn first_argument_is_string_literal(masked: &str, raw: &str, after_name: usize) -> bool {
    let Some((start, end)) = first_argument_span(masked, after_name) else {
        return false;
    };
    let (Some(raw_arg), Some(masked_arg)) = (raw.get(start..end), masked.get(start..end)) else {
        return false;
    };
    let lead = raw_arg.len() - raw_arg.trim_start().len();
    let trail = raw_arg.len() - raw_arg.trim_end().len();
    let raw_arg = raw_arg.trim();
    if raw_arg.len() < 2 || !raw_arg.starts_with('"') || !raw_arg.ends_with('"') {
        return false;
    }
    masked_arg
        .get(lead + 1..masked_arg.len() - trail - 1)
        .is_some_and(|inner| inner.chars().all(char::is_whitespace))
}

/// Head of the owner's first non-`self` parameter type, when the owner sits
/// in a trait impl that declares no type generics and is not itself generic.
/// The index's copy of the owner's file is parsed, so this is asked last.
fn owner_first_parameter_head(owner: &FunctionSummary, index: &RustIndex) -> Option<String> {
    let files = index.files();
    let source = files.get(&owner.file)?.data().source.as_ref();
    let signature = owner_signature_at_line(source, owner.start_line)?;
    if signature.name != owner.name
        || signature.has_type_generics
        || signature.receiver.is_some() != owner.item.has_self_param
        || !matches!(signature.container, OwnerContainer::TraitImpl { .. })
    {
        return None;
    }
    selecting_type_head(&signature.params.first()?.ty)
}

#[cfg(test)]
mod tests;
