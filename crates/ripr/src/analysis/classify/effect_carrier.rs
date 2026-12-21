//! Effect-state carriers (RIPR-SPEC-0094, Part D): whether a whole-object
//! equality can hold the state a deleted `self.callee(..)` call writes.
//!
//! RIPR-SPEC-0094 Part C lets a whole-object equality confirm observation of
//! an effect-family probe without sharing a token with it, because comparing
//! the resulting state is the canonical way to observe a side effect. That is
//! only sound when the compared object can carry the effect. An
//! `assert_eq!(inv.history(), &[..])` cannot notice a deleted
//! `self.refresh_low_stock(sku)` when `refresh_low_stock` writes only
//! `self.low_stock` and `history` never reads it.
//!
//! The carrier is established once per probe and only for the narrow shape
//! where the written state is statically bounded:
//!
//! 1. The changed expression is exactly `self.callee(args)`, `callee(self, ..)`,
//!    `callee(&mut *self, ..)` or `module::callee(self, ..)` (#6753), with no `?` and no
//!    `&mut` argument, inside a method of an inherent or trait impl in a
//!    parser-backed file.
//! 2. `callee` resolves to exactly one `&mut self` method of the same self
//!    type with no return type and no `&mut` parameter, and no trait,
//!    unparsed or other-type definition shares its name.
//! 3. The callee, and every `self.method(..)` it calls transitively, touches
//!    state only through `self.<field>` accesses: no bare `self`, no free
//!    or path-qualified function call outside `Self`, the self type and std
//!    roots, no macro outside a pure list, no `ref mut` pattern, no interior
//!    mutability (`borrow_mut`, `lock`, atomics, `Cell`), no `unsafe`, and
//!    every transitive `self.method(..)` resolves the same way. A std path
//!    into I/O, the environment, processes or threads, and a mutating call
//!    on a parameter or local, also leave the object.
//! 4. The owner itself, apart from the changed call, reads no written field,
//!    uses no bare `self` and calls no other reading self method.
//!
//! When any gate fails the probe keeps the Part C reading (any whole-object
//! equality confirms). That is the conservative direction here: refusing the
//! confirmation turns an `exposed` reading into an actionable gap, and a
//! wrong actionable signal is worse than a missed advisory.
//!
//! An established carrier refuses a whole-object equality only when every
//! identifier in it is provably unable to hold a written field: it names no
//! written field, no method of the self type that reads one (transitively),
//! no self-type path, and every binding it compares is a `let` whose
//! initializer is itself provably non-carrying. Unknown bindings, unresolved
//! methods on a binding, and method names defined on other types all count
//! as carriers. A test that calls a `&mut self` reader other than the owner
//! (`inv.reorder()`) may move the written state into any field before it
//! asserts, so every whole-object equality in it is admitted. Mock
//! expectations and snapshots are never refused.

mod handoffs;
mod initializers;

use self::initializers::TestBody;
use super::super::rust_index::{FunctionSummary, OracleFact, RustIndex, TestSummary};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::FunctionContainer;
use crate::domain::{OracleKind, Probe, ProbeFamily};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

mod methods;
mod recording;

use methods::{MethodCensus, SelfTypeMethods};

/// Bound on transitive `self.method(..)` resolution and on `let` chains.
const MAX_DEPTH: usize = 6;
const MAX_BINDING_DEPTH: usize = 3;

/// Methods on a field that only read it.
const READ_ONLY_METHODS: &[&str] = &[
    "as_ref",
    "as_slice",
    "abs",
    "as_bytes",
    "as_str",
    "binary_search",
    "checked_add",
    "checked_sub",
    "clone",
    "cloned",
    "cmp",
    "contains",
    "contains_key",
    "copied",
    "ends_with",
    "eq",
    "first",
    "get",
    "get_key_value",
    "is_empty",
    "is_none",
    "is_some",
    "iter",
    "keys",
    "last",
    "len",
    "map",
    "max",
    "min",
    "partial_cmp",
    "range",
    "saturating_add",
    "saturating_sub",
    "starts_with",
    "to_owned",
    "to_string",
    "to_vec",
    "trim",
    "unwrap_or",
    "unwrap_or_default",
    "unwrap_or_else",
    "values",
];

/// Methods that, called as a discarded statement, only store into the field.
const WRITE_ONLY_METHODS: &[&str] = &[
    "clear",
    "extend",
    "insert",
    "pop",
    "pop_back",
    "pop_front",
    "push",
    "push_back",
    "push_front",
    "push_str",
    "remove",
    "truncate",
];

/// Shared-ownership handles whose value may alias the object's state.
const SHARED_HANDLES: &[&str] = &["Arc", "Rc", "Weak"];

/// Methods that only finish an in-object chain (`entry(..).or_insert(0)`).
const CHAIN_METHODS: &[&str] = &[
    "and_modify",
    "collect",
    "expect",
    "is_err",
    "is_ok",
    "ok",
    "or_default",
    "or_insert",
    "or_insert_with",
    "unwrap",
];

/// Uppercase std types whose constructors cannot return the receiver.
const STD_VALUE_TYPES: &[&str] = &[
    "BTreeMap", "BTreeSet", "Box", "HashMap", "HashSet", "Option", "Result", "Vec", "VecDeque",
];

/// Collection methods that change only the collection they are called on.
const COLLECTION_MUTATORS: &[&str] = &[
    "append",
    "clear",
    "dedup",
    "drain",
    "entry",
    "extend",
    "insert",
    "pop",
    "pop_back",
    "pop_front",
    "push",
    "push_back",
    "push_front",
    "push_str",
    "remove",
    "reserve",
    "resize",
    "retain",
    "reverse",
    "shrink_to_fit",
    "sort",
    "sort_by",
    "sort_by_key",
    "sort_unstable",
    "swap_remove",
    "truncate",
];

/// std modules whose functions reach state outside the object.
const STD_EFFECT_MODULES: &[&str] = &["env", "fs", "io", "net", "process", "sync", "thread"];

/// Identifiers that mark state a `self.<field>` scan cannot see.
const OPAQUE_STATE_MARKERS: &[&str] = &[
    "AtomicBool",
    "AtomicI32",
    "AtomicI64",
    "AtomicU32",
    "AtomicU64",
    "AtomicUsize",
    "Cell",
    "borrow",
    "get_mut",
    "Mutex",
    "RefCell",
    "RwLock",
    "borrow_mut",
    "compare_exchange",
    "fetch_add",
    "fetch_and",
    "fetch_or",
    "fetch_sub",
    "lock",
    "store",
    "swap",
    "try_borrow_mut",
    "try_lock",
    "unsafe",
];

/// Macros that neither write state nor perform I/O.
const PURE_MACROS: &[&str] = &[
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "format",
    "matches",
    "panic",
    "unreachable",
    "vec",
];

#[cfg(test)]
thread_local! {
    static INITIALIZER_INDEX_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test-body tokenizations performed on this thread (#7049 item 2).
    pub(in crate::analysis) static TEST_BODY_TOKENIZE_COUNT: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

const KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "false", "fn",
    "for", "if", "impl", "in", "let", "loop", "match", "move", "mut", "ref", "return", "static",
    "struct", "super", "true", "type", "use", "where", "while",
];

#[derive(Clone, Debug, PartialEq, Eq)]
enum Tok {
    Ident(String),
    Punct(char),
}

fn tokenize(text: &str) -> Vec<Tok> {
    let masked = mask_comments_and_strings(text);
    let mut tokens = Vec::new();
    let mut current = String::new();
    for ch in masked.chars() {
        if ch.is_alphanumeric() || ch == '_' {
            current.push(ch);
            continue;
        }
        if !current.is_empty() {
            tokens.push(Tok::Ident(std::mem::take(&mut current)));
        }
        if !ch.is_whitespace() {
            tokens.push(Tok::Punct(ch));
        }
    }
    if !current.is_empty() {
        tokens.push(Tok::Ident(current));
    }
    tokens
}

fn ident(tokens: &[Tok], index: usize) -> Option<&str> {
    match tokens.get(index) {
        Some(Tok::Ident(name)) => Some(name.as_str()),
        _ => None,
    }
}

fn punct(tokens: &[Tok], index: usize, ch: char) -> bool {
    tokens.get(index) == Some(&Tok::Punct(ch))
}

/// Index of the token closing the bracket opened at `open`.
fn matching_close(tokens: &[Tok], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (index, token) in tokens.iter().enumerate().skip(open) {
        match token {
            Tok::Punct('(' | '[' | '{') => depth += 1,
            Tok::Punct(')' | ']' | '}') => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

pub(in crate::analysis::classify) fn base_type_name(self_ty: &str) -> Option<&str> {
    let without_generics = self_ty.trim().split('<').next()?.trim();
    let base = without_generics.rsplit("::").next()?.trim();
    let plain = base.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && base.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    plain.then_some(base)
}

fn container_self_type(container: &FunctionContainer) -> Option<&str> {
    match container {
        FunctionContainer::Inherent { self_ty } | FunctionContainer::TraitImpl { self_ty, .. } => {
            base_type_name(self_ty)
        }
        _ => None,
    }
}

/// Split a function's text into signature tokens and body tokens (after the
/// first `{`).
fn split_signature(function: &FunctionSummary) -> Option<(Vec<Tok>, Vec<Tok>)> {
    let tokens = tokenize(&function.body);
    let open = tokens.iter().position(|token| *token == Tok::Punct('{'))?;
    let body = tokens[open..].to_vec();
    let mut signature = tokens;
    signature.truncate(open);
    Some((signature, body))
}

#[derive(Default)]
struct FieldUse {
    reads: BTreeSet<String>,
    writes: BTreeSet<String>,
    self_calls: BTreeSet<String>,
    /// A bare `self` (passed, returned, dereferenced or cloned whole).
    whole_self: bool,
    /// A free function call, a non-pure macro, or opaque state.
    opaque: bool,
}

/// `scan_field_use` over a function's body. An inline format capture of the
/// receiver (`format!("{self:?}")`) sits in a masked string, so it is read
/// from the raw text and counts as a bare `self` (#7046 review).
fn function_field_use(function: &FunctionSummary) -> Option<FieldUse> {
    let (signature, body) = split_signature(function)?;
    if function.item.has_self_param {
        let mut uses = scan_field_use(&body, "self");
        if inline_format_captures(&function.body)
            .iter()
            .any(|capture| capture == "self")
        {
            uses.whole_self = true;
        }
        return Some(uses);
    }
    let (_param_index, param) = free_fn_mut_self_param_name(&signature)?;
    Some(free_fn_field_use(&body, &param))
}

/// Field reads/writes through the free helper's `&mut Self` parameter, treated
/// like `self.<field>` on a method body (#6579).
fn free_fn_field_use(body: &[Tok], param: &str) -> FieldUse {
    let mut aliased = body.to_vec();
    for token in &mut aliased {
        if let Tok::Ident(name) = token
            && name == param
        {
            *token = Tok::Ident("self".to_string());
        }
    }
    scan_field_use(&aliased, "self")
}

fn name_at(tokens: &[Tok], index: usize) -> Option<&str> {
    ident(tokens, index)
}

/// Index and identifier of the first shared `&Self`-typed parameter on a free `fn`.
fn free_fn_borrow_self_param_name(signature: &[Tok], self_ty: &str) -> Option<(usize, String)> {
    let base = base_type_name(self_ty)?;
    let open = signature
        .iter()
        .position(|token| *token == Tok::Punct('('))?;
    let mut index = open + 1;
    let mut param_index = 0usize;
    while index < signature.len() && !punct(signature, index, ')') {
        let start = index;
        let mut depth = 0isize;
        let mut end = index;
        while let Some(token) = signature.get(end) {
            match token {
                Tok::Punct('(' | '[' | '<') => depth += 1,
                Tok::Punct(')' | ']' | '>') if depth == 0 => break,
                Tok::Punct(')' | ']' | '>') => depth -= 1,
                Tok::Punct(',') if depth == 0 => break,
                _ => {}
            }
            end += 1;
        }
        let param = &signature[start..end];
        let shared_borrow = param.iter().enumerate().any(|(at, token)| {
            *token == Tok::Punct('&') && param.get(at + 1) != Some(&Tok::Ident("mut".to_string()))
        });
        let names_type = param
            .iter()
            .any(|token| matches!(token, Tok::Ident(name) if name == base));
        if shared_borrow && names_type {
            let name = param.iter().find_map(|token| {
                let Tok::Ident(name) = token else {
                    return None;
                };
                (!KEYWORDS.contains(&name.as_str())).then(|| name.clone())
            })?;
            return Some((param_index, name));
        }
        param_index += 1;
        index = end + 1;
    }
    free_fn_mut_self_param_name(signature)
}

fn resolve_unique_free_helper<'a>(index: &'a RustIndex, name: &str) -> Option<&'a FunctionSummary> {
    let name = name.strip_prefix("r#").unwrap_or(name);
    let candidates: Vec<_> = index
        .functions()
        .iter()
        .filter(|function| {
            function.name == name
                && !function.item.has_self_param
                && matches!(
                    function.item.container,
                    FunctionContainer::Free | FunctionContainer::Unknown
                )
        })
        .collect();
    match candidates.as_slice() {
        [only] => Some(*only),
        _ => None,
    }
}

fn free_fn_return_expression_tokens(function: &FunctionSummary, self_ty: &str) -> Option<Vec<Tok>> {
    let (signature, body) = split_signature(function)?;
    if signature
        .iter()
        .enumerate()
        .any(|(index, _)| punct(&signature, index, '-') && punct(&signature, index + 1, '>'))
        && signature_return_names_receiver(&signature, self_ty)
    {
        return None;
    }
    let open = body.iter().position(|token| *token == Tok::Punct('{'))?;
    let mut return_tokens = None;
    let mut index = open + 1;
    while index < body.len() {
        if matches!(body.get(index), Some(Tok::Ident(word)) if word == "return") {
            let start = index + 1;
            let mut end = start;
            let mut depth = 0isize;
            while let Some(token) = body.get(end) {
                match token {
                    Tok::Punct('(' | '[' | '{') => depth += 1,
                    Tok::Punct(')' | ']' | '}') if depth == 0 => break,
                    Tok::Punct(')' | ']' | '}') => depth -= 1,
                    Tok::Punct(';') if depth <= 0 => break,
                    _ => {}
                }
                end += 1;
            }
            return_tokens = Some(body[start..end].to_vec());
            break;
        }
        index += 1;
    }
    if let Some(tokens) = return_tokens {
        return Some(tokens);
    }
    let close = body.iter().rposition(|token| *token == Tok::Punct('}'))?;
    let mut start = open + 1;
    while start < close && matches!(body.get(start), Some(Tok::Punct(';'))) {
        start += 1;
    }
    let mut end = close;
    while end > start && matches!(body.get(end - 1), Some(Tok::Punct(';'))) {
        end -= 1;
    }
    if start >= end {
        return None;
    }
    Some(body[start..end].to_vec())
}

fn signature_return_names_receiver(signature: &[Tok], self_ty: &str) -> bool {
    let arrow = signature
        .iter()
        .position(|token| *token == Tok::Punct('-'))
        .filter(|index| punct(signature, index + 1, '>'));
    let Some(arrow) = arrow else {
        return false;
    };
    let tail: String = signature[arrow + 2..]
        .iter()
        .filter_map(|token| match token {
            Tok::Ident(name) => Some(name.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("");
    tail == "Self" || base_type_name(self_ty).is_some_and(|base| tail == base)
}

fn top_level_argument_at(args: &[Tok], want: usize) -> Option<&[Tok]> {
    let mut arg_index = 0usize;
    let mut start = 0usize;
    let mut depth = 0isize;
    for (at, token) in args.iter().enumerate() {
        match token {
            Tok::Punct('(' | '[' | '<' | '{') => depth += 1,
            Tok::Punct(')' | ']' | '>' | '}') => depth -= 1,
            Tok::Punct(',') if depth == 0 => {
                if arg_index == want {
                    return Some(&args[start..at]);
                }
                arg_index += 1;
                start = at + 1;
            }
            _ => {}
        }
    }
    (arg_index == want).then(|| &args[start..])
}

fn receiver_argument_binding_tokens(args: &[Tok], param_index: usize) -> Option<Vec<Tok>> {
    let arg = top_level_argument_at(args, param_index)?;
    let mut at = 0usize;
    while at < arg.len() && punct(arg, at, ',') {
        at += 1;
    }
    if punct(arg, at, '&') {
        at += 1;
        if ident(arg, at) == Some("mut") {
            return None;
        }
    }
    let name = ident(arg, at)?.to_string();
    if name == "self" || name.starts_with(|c: char| c.is_uppercase()) {
        return None;
    }
    let rest = at + 1;
    if rest < arg.len() && !punct(arg, rest, ',') {
        return None;
    }
    Some(vec![Tok::Ident(name)])
}

fn substitute_param_tokens(tokens: &[Tok], param: &str, arg_root: &[Tok]) -> Vec<Tok> {
    let mut out = Vec::with_capacity(tokens.len());
    for token in tokens {
        if let Tok::Ident(name) = token
            && name == param
        {
            out.extend(arg_root.iter().cloned());
            continue;
        }
        out.push(token.clone());
    }
    out
}

/// Index and identifier of the first `&mut` parameter on a free `fn`.
fn free_fn_mut_self_param_name(signature: &[Tok]) -> Option<(usize, String)> {
    let open = signature
        .iter()
        .position(|token| *token == Tok::Punct('('))?;
    let mut index = open + 1;
    let mut param_index = 0usize;
    while index < signature.len() && !punct(signature, index, ')') {
        let start = index;
        let mut depth = 0isize;
        let mut end = index;
        while let Some(token) = signature.get(end) {
            match token {
                Tok::Punct('(' | '[' | '<') => depth += 1,
                Tok::Punct(')' | ']' | '>') if depth == 0 => break,
                Tok::Punct(')' | ']' | '>') => depth -= 1,
                Tok::Punct(',') if depth == 0 => break,
                _ => {}
            }
            end += 1;
        }
        let param = &signature[start..end];
        let mut_borrow = param
            .windows(2)
            .any(|pair| pair[0] == Tok::Punct('&') && pair[1] == Tok::Ident("mut".to_string()));
        if mut_borrow {
            let name = param.iter().find_map(|token| {
                let Tok::Ident(name) = token else {
                    return None;
                };
                (!KEYWORDS.contains(&name.as_str())).then(|| name.clone())
            })?;
            return Some((param_index, name));
        }
        param_index += 1;
        index = end + 1;
    }
    None
}

fn statement_start(tokens: &[Tok], index: usize) -> bool {
    index == 0 || matches!(tokens.get(index - 1), Some(Tok::Punct(';' | '{' | '}')))
}

fn assignment_at(tokens: &[Tok], index: usize) -> bool {
    match tokens.get(index) {
        Some(Tok::Punct('=')) => !punct(tokens, index + 1, '=') && !punct(tokens, index + 1, '>'),
        Some(Tok::Punct('+' | '-' | '*' | '/' | '%' | '|' | '&' | '^')) => {
            punct(tokens, index + 1, '=') && !punct(tokens, index + 2, '=')
        }
        Some(Tok::Punct('<')) => punct(tokens, index + 1, '<') && punct(tokens, index + 2, '='),
        Some(Tok::Punct('>')) => punct(tokens, index + 1, '>') && punct(tokens, index + 2, '='),
        _ => false,
    }
}

fn scan_field_use(body: &[Tok], receiver: &str) -> FieldUse {
    let mut uses = FieldUse::default();
    for (index, token) in body.iter().enumerate() {
        let Tok::Ident(name) = token else { continue };
        if OPAQUE_STATE_MARKERS.contains(&name.as_str()) {
            uses.opaque = true;
        }
        if name == "ref" && ident(body, index + 1) == Some("mut") {
            // A `ref mut` pattern binding writes through a place the
            // `self.<field>` scan does not attribute.
            uses.opaque = true;
        }
        let previous_is_path =
            index > 0 && (punct(body, index - 1, '.') || punct(body, index - 1, ':'));
        if name == receiver {
            scan_self_access(body, index, &mut uses);
            continue;
        }
        if index > 0
            && punct(body, index - 1, ':')
            && punct(body, index + 1, '(')
            && name.starts_with(|c: char| c.is_lowercase() || c == '_')
            && !path_root(body, index).is_some_and(|root| STD_ROOTS.contains(&root))
        {
            // A path-qualified function (`Audit::record(..)`,
            // `crate::audit::record(..)`) can reach global state like a free
            // call. An associated function of the self type
            // (`Self::record()`) is not traversed, so it counts too (#7046
            // review); only std roots stay bounded.
            uses.opaque = true;
        }
        if index > 0
            && punct(body, index - 1, ':')
            && path_segments(body, index)
                .iter()
                .any(|segment| STD_EFFECT_MODULES.contains(segment))
        {
            // A std path into I/O, the environment, processes or threads
            // (`std::fs::write(..)`) leaves the object (#7046 review).
            uses.opaque = true;
        }
        if index >= 2
            && punct(body, index - 1, '.')
            && punct(body, index + 1, '(')
            && ident(body, index - 2) != Some("self")
            && !READ_ONLY_METHODS.contains(&name.as_str())
            && !COLLECTION_MUTATORS.contains(&name.as_str())
            && !CHAIN_METHODS.contains(&name.as_str())
        {
            // A later method in a chain (`self.f.as_ref().write_all(..)`,
            // `self.tx.clone().send(..)`) may publish state outside the
            // receiver (#7046 review).
            uses.opaque = true;
        }
        if index >= 1
            && punct(body, index - 1, '.')
            && punct(body, index + 1, ':')
            && punct(body, index + 2, ':')
            && punct(body, index + 3, '<')
            && !READ_ONLY_METHODS.contains(&name.as_str())
            && !COLLECTION_MUTATORS.contains(&name.as_str())
            && !CHAIN_METHODS.contains(&name.as_str())
        {
            // A turbofish method call (`self.events.record::<Low>(..)`,
            // `self.flush::<T>()`) hides its `(` behind generic arguments,
            // so neither the field walk nor the self-call scan sees it
            // (#7046 review).
            uses.opaque = true;
        }
        if previous_is_path || KEYWORDS.contains(&name.as_str()) {
            continue;
        }
        if punct(body, index + 1, '.')
            && let Some(method) = ident(body, index + 2)
            && punct(body, index + 3, '(')
            && !READ_ONLY_METHODS.contains(&method)
        {
            // A mutating call on a parameter or local (`sink.record(..)`,
            // `w.write_all(..)`) can write through a shared handle the
            // `self.<field>` scan does not attribute (#7046 review).
            uses.opaque = true;
        }
        if punct(body, index + 1, '!') {
            if !PURE_MACROS.contains(&name.as_str()) {
                uses.opaque = true;
            }
            continue;
        }
        let lowercase = name.starts_with(|c: char| c.is_lowercase() || c == '_');
        if lowercase && punct(body, index + 1, '(') {
            // A free function call can reach global state.
            uses.opaque = true;
        }
    }
    uses
}

fn scan_self_access(body: &[Tok], index: usize, uses: &mut FieldUse) {
    if !punct(body, index + 1, '.') {
        uses.whole_self = true;
        return;
    }
    let Some(name) = ident(body, index + 2) else {
        uses.whole_self = true;
        return;
    };
    if punct(body, index + 3, '(') {
        uses.self_calls.insert(name.to_string());
        return;
    }
    let field = name.to_string();
    if index >= 2 && ident(body, index - 1) == Some("mut") && punct(body, index - 2, '&') {
        uses.reads.insert(field.clone());
        uses.writes.insert(field);
        return;
    }
    // Walk nested field accesses (`self.a.b`) to the first method, index or
    // operator.
    let mut cursor = index + 3;
    while punct(body, cursor, '.')
        && ident(body, cursor + 1).is_some()
        && !punct(body, cursor + 2, '(')
    {
        cursor += 2;
    }
    if punct(body, cursor, '[') {
        uses.reads.insert(field.clone());
        uses.writes.insert(field);
        return;
    }
    if assignment_at(body, cursor) {
        uses.writes.insert(field);
        return;
    }
    if punct(body, cursor, '.')
        && let Some(method) = ident(body, cursor + 1)
        && punct(body, cursor + 2, '(')
    {
        let read_only = READ_ONLY_METHODS.contains(&method);
        if !read_only && !COLLECTION_MUTATORS.contains(&method) {
            // A field method outside the known in-object operations
            // (`self.file.write_all(..)`, `self.sink.publish(..)`) may
            // publish state outside the receiver (#7046 review).
            uses.opaque = true;
        }
        let statement = statement_start(body, index)
            && matching_close(body, cursor + 2).is_some_and(|close| punct(body, close + 1, ';'));
        // A discarded call reads the field unless it only stores into it
        // (`self.low_stock.clone_into(&mut self.log)` reads `low_stock`).
        if read_only || !statement || !WRITE_ONLY_METHODS.contains(&method) {
            uses.reads.insert(field.clone());
        }
        if !read_only {
            uses.writes.insert(field);
        }
        return;
    }
    uses.reads.insert(field);
}

/// The `(` opening the argument list that holds `index`.
fn enclosing_call_open(tokens: &[Tok], index: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut cursor = index;
    while cursor > 0 {
        cursor -= 1;
        match tokens.get(cursor) {
            Some(Tok::Punct(')')) => depth += 1,
            Some(Tok::Punct('(')) if depth == 0 => return Some(cursor),
            Some(Tok::Punct('(')) => depth -= 1,
            _ => {}
        }
    }
    None
}

/// The declared field types of the self type's one `struct` definition in
/// the workspace, by field name; `None` when it is missing, defined more than
/// once, generic or not a braced struct.
pub(in crate::analysis::classify) fn self_type_field_types(
    self_ty: &str,
    index: &RustIndex,
) -> Option<BTreeMap<String, String>> {
    let mut found = None;
    for facts in index.files().values() {
        let source =
            crate::analysis::language::mask_rust_comments_and_strings(&facts.data().source);
        let needle = format!("struct {self_ty}");
        for (start, matched) in source.match_indices(&needle) {
            let before_ok = !source[..start]
                .chars()
                .next_back()
                .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_');
            let rest = source[start + matched.len()..].trim_start();
            if !before_ok || rest.starts_with(|ch: char| ch.is_ascii_alphanumeric() || ch == '_') {
                continue;
            }
            if found.is_some() {
                return None;
            }
            let body = rest.strip_prefix('{')?;
            let mut depth = 0usize;
            let mut end = None;
            for (offset, ch) in body.char_indices() {
                match ch {
                    '{' | '(' | '[' | '<' => depth += 1,
                    '}' if depth == 0 => {
                        end = Some(offset);
                        break;
                    }
                    '}' | ')' | ']' | '>' => depth = depth.saturating_sub(1),
                    _ => {}
                }
            }
            found = Some(parse_struct_fields(&body[..end?])?);
        }
    }
    found
}

fn parse_struct_fields(body: &str) -> Option<BTreeMap<String, String>> {
    let mut fields = BTreeMap::new();
    let mut depth = 0usize;
    let mut entry_start = 0;
    for (index, ch) in body.char_indices().chain([(body.len(), ',')]) {
        match ch {
            '(' | '[' | '<' | '{' => depth += 1,
            ')' | ']' | '>' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                let entry = body[entry_start..index].trim();
                entry_start = index + 1;
                if entry.is_empty() {
                    continue;
                }
                let (name, ty) = entry.split_once(':')?;
                let name = name
                    .split_whitespace()
                    .last()?
                    .trim_start_matches(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_');
                fields.insert(name.to_string(), ty.trim().to_string());
            }
            _ => {}
        }
    }
    Some(fields)
}

/// Whether every type name in `ty` is a std collection, wrapper or
/// primitive, so field methods and operators run no user code. A name the
/// workspace also defines or imports from a non-std path (`type Vec<T> = ..`,
/// `use my::HashMap`, `struct Vec`) is not the std item (#18001).
fn std_only_type(ty: &str, shadowed: &BTreeSet<String>) -> bool {
    ty.split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
        .filter(|segment| !segment.is_empty())
        .all(|segment| {
            (STD_FIELD_TYPES.contains(&segment) || STD_ROOTS.contains(&segment))
                && !shadowed.contains(segment)
        })
}

/// The std-looking names some workspace file declares (`type`, `struct`,
/// `enum`, `union`, `trait`, `mod`) or imports through a non-std `use` path.
/// Workspace-wide and unscoped on purpose: a same-named item anywhere may be
/// the one the field type resolves to. `None` when a file is read by the
/// lexical fallback, since its declarations cannot be trusted (fail closed).
fn shadowed_std_names(index: &RustIndex) -> Option<BTreeSet<String>> {
    let mut shadowed = BTreeSet::new();
    for facts in index.files().values() {
        if facts.used_lexical_fallback {
            return None;
        }
        let tokens = tokenize(&facts.data().source);
        let is_std_like = |name: &str| STD_FIELD_TYPES.contains(&name) || STD_ROOTS.contains(&name);
        let mut at = 0;
        while at < tokens.len() {
            match ident(&tokens, at) {
                Some("type" | "struct" | "enum" | "union" | "trait" | "mod") => {
                    if let Some(name) = ident(&tokens, at + 1).filter(|name| is_std_like(name)) {
                        shadowed.insert(name.to_string());
                    }
                }
                Some("use") => {
                    let end = tokens[at..]
                        .iter()
                        .position(|token| *token == Tok::Punct(';'))
                        .map_or(tokens.len(), |offset| at + offset);
                    let statement = &tokens[at + 1..end];
                    // Each imported path is judged by its own root, so a
                    // root-level group (`use {std::x::Vec, my::HashMap};`)
                    // cannot hide a non-std name behind a std first path.
                    let grouped_root = statement.first() == Some(&Tok::Punct('{'));
                    let mut root: Option<&str> = None;
                    let mut depth = 0usize;
                    let mut path_start = true;
                    for token in statement {
                        match token {
                            Tok::Punct('{') => {
                                depth += 1;
                                if grouped_root && depth == 1 {
                                    path_start = true;
                                }
                            }
                            Tok::Punct('}') => depth = depth.saturating_sub(1),
                            Tok::Punct(',') if grouped_root && depth == 1 => path_start = true,
                            Tok::Punct(_) => {}
                            Tok::Ident(name) => {
                                if path_start {
                                    root = Some(name.as_str());
                                    path_start = false;
                                }
                                if is_std_like(name)
                                    && !matches!(root, Some("std" | "core" | "alloc"))
                                {
                                    shadowed.insert(name.clone());
                                }
                            }
                        }
                    }
                    at = end;
                }
                _ => {}
            }
            at += 1;
        }
    }
    Some(shadowed)
}

/// Run-local method lookups. Each table is built on first use.
pub(in crate::analysis) struct EffectMethods<'a> {
    index: &'a RustIndex,
    names: OnceLock<Arc<BTreeSet<String>>>,
    census: OnceLock<MethodCensus<'a>>,
    shadowed: OnceLock<Option<Arc<BTreeSet<String>>>>,
    #[cfg(test)]
    visits: std::sync::atomic::AtomicUsize,
}

impl<'a> EffectMethods<'a> {
    pub(super) fn new(index: &'a RustIndex) -> Self {
        Self {
            index,
            names: OnceLock::new(),
            census: OnceLock::new(),
            shadowed: OnceLock::new(),
            #[cfg(test)]
            visits: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    fn names(&self, index: &RustIndex) -> Arc<BTreeSet<String>> {
        if !std::ptr::eq(self.index, index) {
            return self.collect_names(index);
        }
        Arc::clone(self.names.get_or_init(|| self.collect_names(self.index)))
    }

    /// `None` when shadowing cannot be resolved for `index`.
    fn shadowed_std_names(&self, index: &RustIndex) -> Option<Arc<BTreeSet<String>>> {
        if !std::ptr::eq(self.index, index) {
            return shadowed_std_names(index).map(Arc::new);
        }
        self.shadowed
            .get_or_init(|| shadowed_std_names(self.index).map(Arc::new))
            .clone()
    }

    fn for_type(&self, self_ty: &str) -> SelfTypeMethods<'_> {
        self.census
            .get_or_init(|| MethodCensus::collect(self.index))
            .for_type(self_ty)
    }

    fn collect_names(&self, index: &RustIndex) -> Arc<BTreeSet<String>> {
        Arc::new(
            index
                .functions()
                .iter()
                .filter(|function| {
                    #[cfg(test)]
                    self.visits
                        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    methods::is_method_candidate(function)
                })
                .map(|function| function.name.clone())
                .collect(),
        )
    }
}

type TestBodyCacheKey = (PathBuf, usize, u64);
type TestBodyCache = RefCell<BTreeMap<TestBodyCacheKey, Arc<TestBody>>>;

/// The owner-side half: the fields the deleted call may write and the
/// self-type methods that read one of them.
pub(in crate::analysis) struct EffectStateCarrier<'a> {
    index: &'a RustIndex,
    self_ty: String,
    written_fields: BTreeSet<String>,
    reader_methods: BTreeSet<String>,
    /// Self-type methods, uncontested by name, that read no written field.
    non_reader_methods: BTreeSet<String>,
    /// Fields any self-type method touches through `self.<field>`. A field
    /// read on a test binding outside this set (`app.inventory`) may hold
    /// the receiver itself.
    self_fields: BTreeSet<String>,
    /// Every name defined as a method anywhere in the workspace.
    any_method: Arc<BTreeSet<String>>,
    /// Reader methods other than the owner that take `&mut self`: a test
    /// that calls one can move the written state into any field before it
    /// asserts (`inv.reorder()` turning `low_stock` into log entries).
    mutating_readers: BTreeSet<String>,
    /// The owner method whose call on a test binding may feed the assertion
    /// (`receive`, `add`, ...). Used with `binding_untouched_after_owner_call`
    /// (#6579 / #7688 review).
    owner_name: String,
    /// The probe hands the receiver to a call whose writes were not bounded
    /// (RIPR-SPEC-0094 Part D, unbounded receiver effect): a whole-object
    /// equality that only compares projections of a binding refuses.
    unbounded: bool,
    /// The resolved callee the owner hands the receiver to; empty when the
    /// carrier was not established from a strictly resolved callee, which
    /// keeps the cloned-receipt handoff (#18000) closed for it.
    callee_name: String,
    derived_scalar_clone: OnceLock<bool>,
    /// Tokenized test bodies and their lazy initializer indexes, keyed by `(file, start_line, body hash)`.
    test_body_cache: TestBodyCache,
}

impl<'a> EffectStateCarrier<'a> {
    /// #9766: read the trait double that retains a changed call's argument.
    pub(in crate::analysis) fn recording_double(
        probe: &Probe,
        owner: &FunctionSummary,
        index: &RustIndex,
        complete: bool,
    ) -> Option<recording::RecordingDouble> {
        recording::RecordingDouble::establish(probe, owner, index, complete)
    }

    /// `None` unless every gate in the module docs holds.
    #[cfg(test)]
    fn establish(
        probe: &Probe,
        owner: &FunctionSummary,
        index: &'a RustIndex,
        workspace_complete: bool,
    ) -> Option<Self> {
        Self::establish_with_methods(
            probe,
            owner,
            index,
            workspace_complete,
            &EffectMethods::new(index),
        )
    }

    pub(in crate::analysis) fn establish_with_methods(
        probe: &Probe,
        owner: &FunctionSummary,
        index: &'a RustIndex,
        workspace_complete: bool,
        effect_methods: &EffectMethods<'_>,
    ) -> Option<Self> {
        Self::establish_inner(
            probe,
            owner,
            index,
            workspace_complete,
            effect_methods,
            false,
        )
    }

    /// `relaxed` skips the gates whose failure only means "the state this
    /// callee writes is not provably confined to the object" (field types,
    /// owner reads): the carrier then only decides which compared
    /// projections read a written field, never that a projection is safe.
    fn establish_inner(
        probe: &Probe,
        owner: &FunctionSummary,
        index: &'a RustIndex,
        workspace_complete: bool,
        effect_methods: &EffectMethods<'_>,
        relaxed: bool,
    ) -> Option<Self> {
        // An omitted file may hold a same-name method, a `Drop` impl or the
        // self type's definition, so a partial index proves nothing bounded
        // (#7046 review).
        if !workspace_complete {
            return None;
        }
        if !matches!(
            probe.family,
            ProbeFamily::CallDeletion | ProbeFamily::SideEffect
        ) || !owner.item.has_self_param
        {
            return None;
        }
        let parser_backed = index
            .files()
            .get(&owner.file)
            .is_some_and(|facts| !facts.used_lexical_fallback);
        if !parser_backed {
            return None;
        }
        let self_ty = container_self_type(&owner.item.container)?;
        // A mismatched reach context must never lend definitions from its index.
        let local;
        let methods = if std::ptr::eq(effect_methods.index, index) {
            effect_methods.for_type(self_ty)
        } else {
            local = MethodCensus::collect(index);
            local.for_type(self_ty)
        };
        let (callee, callee_name) =
            resolve_effect_callee(&probe.expression, owner, self_ty, index, &methods)?;
        let (signature, _) = split_signature(callee)?;
        if callee.item.has_self_param {
            if !mut_self_without_return(&signature) {
                return None;
            }
        } else if !free_fn_takes_mut_self(&signature, self_ty)
            || !fn_signature_has_no_return(&signature)
        {
            return None;
        }
        // A user `Drop` impl runs on values a collection mutator removes or
        // replaces, so an in-object store may still reach outside the object
        // (#7046 review).
        if !relaxed
            && index.functions().iter().any(|function| {
                function.name == "drop"
                    && matches!(
                        &function.item.container,
                        FunctionContainer::TraitImpl { trait_path, .. }
                            if trait_path.rsplit("::").next() == Some("Drop")
                    )
            })
        {
            return None;
        }
        let written_fields = transitive_writes(callee, &methods)?;
        if written_fields.is_empty() {
            return None;
        }
        // A field method or operator dispatches through the field's type: a
        // user type's `push` or `AddAssign` may publish state, so every
        // written field must be declared with std and primitive types only
        // (#7046 review).
        if !relaxed {
            let field_types = self_type_field_types(self_ty, index)?;
            let shadowed = effect_methods.shadowed_std_names(index)?;
            if !written_fields.iter().all(|field| {
                field_types
                    .get(field.as_str())
                    .is_some_and(|ty| std_only_type(ty, &shadowed))
            }) {
                return None;
            }
        }
        let reader_methods = reader_methods(&methods, &written_fields);
        // The owner itself may read the written state after the call and
        // move it into a field a whole-object equality does compare
        // (`if self.low_stock.contains(..) { self.log.push(..) }`).
        let owner_uses = function_field_use(owner)?;
        if !relaxed
            && owner_uses.whole_self
            && (callee.item.has_self_param
                || !owner_bare_self_only_hands_to_callee(owner, &callee_name))
        {
            return None;
        }
        if !relaxed
            && (owner_uses
                .reads
                .iter()
                .any(|field| written_fields.contains(field))
                || owner_uses
                    .self_calls
                    .iter()
                    .any(|call| *call != callee_name && reader_methods.contains(call)))
        {
            return None;
        }
        let carrier = Self::from_written_fields(
            owner,
            self_ty,
            &methods,
            written_fields,
            reader_methods,
            effect_methods,
            index,
        );
        // The cloned-receipt handoff reads the callee's body under the
        // strict owner checks above, so a relaxed carrier does not lend it.
        Some(if relaxed {
            carrier
        } else {
            Self {
                callee_name,
                ..carrier
            }
        })
    }

    /// A bounded carrier for `written_fields` of `self_ty`: which methods
    /// read them, which never do, and the fields its methods touch.
    fn from_written_fields(
        owner: &FunctionSummary,
        self_ty: &str,
        methods: &SelfTypeMethods<'_>,
        written_fields: BTreeSet<String>,
        reader_methods: BTreeSet<String>,
        effect_methods: &EffectMethods<'_>,
        index: &'a RustIndex,
    ) -> Self {
        let self_fields = methods
            .by_name
            .values()
            .flatten()
            .filter_map(|definition| function_field_use(definition))
            .flat_map(|uses| uses.reads.into_iter().chain(uses.writes))
            .collect();
        let non_reader_methods = methods
            .by_name
            .keys()
            .filter(|name| !methods.is_contested(name) && !reader_methods.contains(**name))
            .map(|name| (*name).to_string())
            .collect();
        let mutating_readers = reader_methods
            .iter()
            .filter(|name| **name != owner.name)
            .filter(|name| {
                methods
                    .by_name
                    .get(name.as_str())
                    .is_some_and(|definitions| {
                        // A `&self` reader that also reaches outside the
                        // object (`publish_low_state` writing a file) moves
                        // the written state just as a `&mut self` one does
                        // (#7046 review).
                        definitions.iter().any(|definition| {
                            split_signature(definition)
                                .is_none_or(|(signature, _)| takes_mut_self(&signature))
                                || function_field_use(definition).is_none_or(|uses| uses.opaque)
                        })
                    })
            })
            .cloned()
            .collect();
        let any_method = effect_methods.names(index);
        Self {
            index,
            self_ty: self_ty.to_owned(),
            written_fields,
            reader_methods,
            non_reader_methods,
            self_fields,
            any_method,
            mutating_readers,
            owner_name: owner.name.clone(),
            unbounded: false,
            callee_name: String::new(),
            derived_scalar_clone: OnceLock::new(),
            test_body_cache: RefCell::new(BTreeMap::new()),
        }
    }

    /// The fail-closed reading when `establish_with_methods` could not bound a
    /// call that hands the receiver to a free or path-qualified function
    /// (`callee(self)`, `callee(&mut *self)`, `callee(&mut self.field)`,
    /// `module::callee(self)`): the written fields are unknown, so a
    /// whole-object equality that compares only projections of a binding
    /// (`s.history()`, `s.log`) cannot be shown to read what the call wrote.
    pub(in crate::analysis) fn unbounded_receiver_effect(
        probe: &Probe,
        owner: &FunctionSummary,
        index: &'a RustIndex,
        workspace_complete: bool,
        effect_methods: &EffectMethods<'_>,
    ) -> Option<Self> {
        if !matches!(
            probe.family,
            ProbeFamily::CallDeletion | ProbeFamily::SideEffect
        ) || !owner.item.has_self_param
            || !hands_receiver_mutably(&probe.expression)
        {
            return None;
        }
        // What the owner itself reads of the receiver outside the lending
        // call: it may carry the written state into a field a projection
        // does compare (`set_low(&mut self.low, ..); if self.low {
        // self.log.push(..) }`), so the refusal would withhold true credit
        // and the Part C reading is kept instead (#6753 review).
        let owner_uses = owner_field_use_outside(owner, &probe.expression)?;
        // A resolved callee whose writes are known keeps the field-level
        // reading (a projection that reads a written field still confirms);
        // only the unknown-writes case refuses every projection.
        if let Some(carrier) = Self::establish_inner(
            probe,
            owner,
            index,
            workspace_complete,
            effect_methods,
            true,
        ) {
            return (!carrier.owner_reads_written(&owner_uses)).then_some(carrier);
        }
        let self_ty = container_self_type(&owner.item.container)?;
        // A call that lends only fields (`std::mem::take(&mut self.log)`,
        // `set_low(&mut self.low, ..)`) can write nothing else of the
        // receiver, so its written state is bounded by those fields whatever
        // the callee is (#6753 review).
        if workspace_complete && let Some(fields) = lent_receiver_fields(&probe.expression) {
            let local;
            let methods = if std::ptr::eq(effect_methods.index, index) {
                effect_methods.for_type(self_ty)
            } else {
                local = MethodCensus::collect(index);
                local.for_type(self_ty)
            };
            let readers = reader_methods(&methods, &fields);
            let carrier = Self::from_written_fields(
                owner,
                self_ty,
                &methods,
                fields,
                readers,
                effect_methods,
                index,
            );
            return (!carrier.owner_reads_written(&owner_uses)).then_some(carrier);
        }
        // Unknown writes: any receiver state the owner reads may carry them.
        if owner_uses.whole_self
            || !owner_uses.reads.is_empty()
            || !owner_uses.self_calls.is_empty()
        {
            return None;
        }
        Some(Self {
            index,
            self_ty: self_ty.to_owned(),
            written_fields: BTreeSet::new(),
            reader_methods: BTreeSet::new(),
            non_reader_methods: BTreeSet::new(),
            self_fields: BTreeSet::new(),
            any_method: Arc::new(BTreeSet::new()),
            mutating_readers: BTreeSet::new(),
            owner_name: owner.name.clone(),
            unbounded: true,
            callee_name: String::new(),
            derived_scalar_clone: OnceLock::new(),
            test_body_cache: RefCell::new(BTreeMap::new()),
        })
    }

    /// Whether the owner, outside the probe call, reads a written field or
    /// calls a reader of one.
    fn owner_reads_written(&self, owner_uses: &FieldUse) -> bool {
        owner_uses.whole_self
            || owner_uses
                .reads
                .iter()
                .any(|field| self.written_fields.contains(field))
            || owner_uses
                .self_calls
                .iter()
                .any(|call| self.reader_methods.contains(call))
    }

    /// Whether every compared operand is a projection of a binding with no
    /// whole receiver anywhere (`None` when a whole receiver or an unknown
    /// value may carry the unbounded write).
    fn projection_only(
        &self,
        tokens: &[Tok],
        body: &TestBody,
        depth: usize,
        visibility_byte: Option<usize>,
    ) -> Option<bool> {
        let mut projected = false;
        for (index, token) in tokens.iter().enumerate() {
            let Tok::Ident(name) = token else { continue };
            let name = name.as_str();
            if index > 0 && punct(tokens, index - 1, '.') {
                continue;
            }
            if index > 0 && punct(tokens, index - 1, '&') {
                continue;
            }
            if name == self.self_ty || name == "Self" || name == "self" {
                return None;
            }
            if SHARED_HANDLES.contains(&name) {
                return None;
            }
            if index > 0 && punct(tokens, index - 1, ':') {
                continue;
            }
            if punct(tokens, index + 1, '!') || punct(tokens, index + 1, ':') {
                continue;
            }
            if punct(tokens, index + 1, '(') {
                let std_call = path_root(tokens, index).is_some_and(|root| {
                    STD_ROOTS.contains(&root) || STD_VALUE_TYPES.contains(&root)
                });
                if KEYWORDS.contains(&name)
                    || name.starts_with(|c: char| c.is_uppercase())
                    || std_call
                {
                    continue;
                }
                if let Some(call_projection) =
                    self.projection_of_free_helper_call(tokens, index, body, depth, visibility_byte)
                {
                    projected |= call_projection;
                    continue;
                }
                // A free function result may be the receiver itself.
                return None;
            }
            if KEYWORDS.contains(&name)
                || name.starts_with(|c: char| c.is_uppercase() || c.is_ascii_digit())
            {
                continue;
            }
            if is_screaming_case(name) {
                return None;
            }
            if punct(tokens, index + 1, '.') {
                projected = true;
                continue;
            }
            // A bare binding: resolved through its single `let` initializer.
            if depth >= MAX_BINDING_DEPTH {
                return None;
            }
            let (annotation, initializer) =
                body.single_let_initializer_at(name, visibility_byte)?;
            if annotation
                .iter()
                .any(|token| matches!(token, Tok::Ident(ty) if *ty == self.self_ty || ty == "Self"))
            {
                return None;
            }
            if initializer.iter().enumerate().any(|(at, token)| {
                matches!(token, Tok::Ident(_)) && punct(initializer, at + 1, '!')
            }) {
                return None;
            }
            projected |= self.projection_only(initializer, body, depth + 1, visibility_byte)?;
        }
        Some(projected)
    }

    /// A read-only helper whose return expression is a projection of the
    /// receiver argument (`history_of(&s)`) can refuse an unbounded effect.
    fn projection_of_free_helper_call(
        &self,
        tokens: &[Tok],
        index: usize,
        body: &TestBody,
        depth: usize,
        visibility_byte: Option<usize>,
    ) -> Option<bool> {
        if depth >= MAX_BINDING_DEPTH {
            return None;
        }
        let open = index + 1;
        let close = matching_close(tokens, open)?;
        let args = &tokens[open + 1..close];
        if path_root(tokens, index).is_some() || (index >= 2 && punct(tokens, index - 1, ':')) {
            return None;
        }
        let callee = resolve_unique_free_helper(self.index, name_at(tokens, index)?)?;
        let (signature, callee_body) = split_signature(callee)?;
        let (param_index, param) = free_fn_borrow_self_param_name(&signature, &self.self_ty)?;
        let uses = free_fn_field_use(&callee_body, &param);
        if !uses.writes.is_empty()
            || uses.whole_self
            || uses.opaque
            || uses
                .reads
                .iter()
                .any(|field| self.written_fields.contains(field))
            || uses
                .self_calls
                .iter()
                .any(|call| self.reader_methods.contains(call))
        {
            return None;
        }
        let return_expr = free_fn_return_expression_tokens(callee, &self.self_ty)?;
        let arg_root = receiver_argument_binding_tokens(args, param_index)?;
        let substituted = substitute_param_tokens(&return_expr, &param, &arg_root);
        self.projection_only(&substituted, body, depth + 1, visibility_byte)
    }

    fn test_body_cache_key(test: &TestSummary) -> TestBodyCacheKey {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};
        let body = test.body.as_str();
        let mut hasher = DefaultHasher::new();
        body.hash(&mut hasher);
        (test.file.clone(), test.start_line, hasher.finish())
    }

    fn cached_test_body(&self, test: &TestSummary) -> Arc<TestBody> {
        let body = test.body.as_str();
        let key = Self::test_body_cache_key(test);
        if let Some(cached) = self.test_body_cache.borrow().get(&key) {
            return Arc::clone(cached);
        }
        #[cfg(test)]
        TEST_BODY_TOKENIZE_COUNT.with(|count| count.set(count.get() + 1));
        let cached = Arc::new(TestBody::from_source(body));
        self.test_body_cache
            .borrow_mut()
            .insert(key, Arc::clone(&cached));
        cached
    }

    /// Whether `assertion` may observe the written state. Only a whole-object
    /// equality is ever refused.
    pub(in crate::analysis) fn admits(&self, test: &TestSummary, assertion: &OracleFact) -> bool {
        if !matches!(assertion.kind, OracleKind::WholeObjectEquality) {
            return true;
        }
        let body = self.cached_test_body(test);
        if self.unbounded {
            return self.owner_binding_untouched_for_assertion(test, assertion)
                && !self.refuses_unbounded(assertion, &body, test);
        }
        if self.owner_binding_untouched_for_assertion(test, assertion) {
            // An inline format capture names its value inside the string
            // literal masked by the tokenizer.
            if self.calls_mutating_reader(&body.tokens)
                || inline_format_captures(&assertion.text)
                    .into_iter()
                    .any(|name| self.may_carry(&[Tok::Ident(name)], &body, 0))
                || {
                    let operands = Self::whole_object_assertion_operand_tokens(&assertion.text);
                    if operands.is_empty() {
                        self.may_carry(&tokenize(&assertion.text), &body, 0)
                    } else {
                        self.may_carry(&operands, &body, 0)
                    }
                }
            {
                return true;
            }
        }
        body.handoff_observers
            .get_or_init(|| handoffs::observers(test, self))
            .get(&assertion.line)
            .is_some_and(|texts| texts.contains(assertion.text.trim().trim_end_matches(';')))
    }

    /// An unbounded receiver effect refuses a whole-object equality whose
    /// operands are all projections of bindings; a whole receiver, an unknown
    /// binding, a free call or an inline format capture keeps Part C.
    fn refuses_unbounded(
        &self,
        assertion: &OracleFact,
        body: &TestBody,
        test: &TestSummary,
    ) -> bool {
        let mut tokens = Self::whole_object_assertion_operand_tokens(&assertion.text);
        if tokens.is_empty() {
            tokens = tokenize(&assertion.text);
        }
        for name in inline_format_captures(&assertion.text) {
            // `{s:?}` compares the whole value.
            tokens.push(Tok::Punct(','));
            tokens.push(Tok::Ident(name));
        }
        let visibility = Some(body.byte_offset_for_line(test.start_line, assertion.line));
        self.projection_only(&tokens, body, 0, visibility) == Some(true)
            && !self.operand_observes_written_fields(&tokens, body, 0, visibility)
    }

    /// Whether compared tokens read a written field the established carrier
    /// bounds (so a projection-only operand still confirms the effect).
    fn operand_observes_written_fields(
        &self,
        tokens: &[Tok],
        body: &TestBody,
        depth: usize,
        visibility_byte: Option<usize>,
    ) -> bool {
        for (index, token) in tokens.iter().enumerate() {
            let Tok::Ident(name) = token else { continue };
            let name = name.as_str();
            if index > 0
                && punct(tokens, index - 1, '.')
                && let Some(field) = ident(tokens, index)
                && self.written_fields.contains(field)
            {
                return true;
            }
            if index > 0 && punct(tokens, index - 1, '.') {
                continue;
            }
            if index > 0 && punct(tokens, index - 1, '&') {
                continue;
            }
            if depth >= MAX_BINDING_DEPTH {
                continue;
            }
            let Some((_, initializer)) = body.single_let_initializer_at(name, visibility_byte)
            else {
                continue;
            };
            if self.operand_observes_written_fields(initializer, body, depth + 1, visibility_byte) {
                return true;
            }
        }
        false
    }

    /// #6579 / #7688 review: refuse a whole-object equality when the test
    /// rewrote the owner-fed binding between the owner call and the assertion.
    fn owner_binding_untouched_for_assertion(
        &self,
        test: &TestSummary,
        assertion: &OracleFact,
    ) -> bool {
        let compared = Self::compared_bindings_in_whole_object_assertion(&assertion.text);
        for binding in &compared {
            if super::reveal::owner_call_preceded_but_rebound_before_read(
                &test.body,
                test.start_line,
                binding,
                &self.owner_name,
                assertion.line,
            ) {
                return false;
            }
        }
        let bindings = self.bindings_calling_owner_before_assertion(test, assertion.line);
        let relevant: BTreeSet<String> = if compared.is_empty() {
            bindings
        } else {
            bindings
                .into_iter()
                .filter(|binding| compared.contains(binding))
                .collect()
        };
        if relevant.is_empty() {
            return true;
        }
        relevant.iter().all(|binding| {
            super::reveal::binding_untouched_after_owner_call(
                &test.body,
                test.start_line,
                binding,
                &self.owner_name,
                assertion.line,
            )
        })
    }

    /// Tokens inside the parentheses of a std whole-object assertion macro.
    fn whole_object_assertion_operand_tokens(assertion: &str) -> Vec<Tok> {
        let tokens = tokenize(assertion.trim());
        let macro_at = tokens.iter().position(|token| {
            matches!(
                token,
                Tok::Ident(name)
                    if name == "assert_eq" || name == "assert_ne" || name == "assert"
            )
        });
        let Some(macro_at) = macro_at else {
            return Vec::new();
        };
        let open = (macro_at + 1..tokens.len()).find(|index| punct(&tokens, *index, '('));
        let Some(open) = open else {
            return Vec::new();
        };
        let Some(close) = matching_close(&tokens, open) else {
            return Vec::new();
        };
        if open + 1 >= close {
            return Vec::new();
        }
        tokens[open + 1..close].to_vec()
    }

    /// The compared receiver binding(s) in a whole-object `assert_eq!` /
    /// `assert_ne!` macro (`assert_eq!(inv, expected)` → `inv`).
    fn compared_bindings_in_whole_object_assertion(assertion: &str) -> BTreeSet<String> {
        let tokens = tokenize(assertion.trim());
        let macro_at = tokens.iter().position(|token| {
            matches!(
                token,
                Tok::Ident(name)
                    if name == "assert_eq" || name == "assert_ne" || name == "assert"
            )
        });
        let Some(macro_at) = macro_at else {
            return BTreeSet::new();
        };
        let open = (macro_at + 1..tokens.len()).find(|index| punct(&tokens, *index, '('));
        let Some(open) = open else {
            return BTreeSet::new();
        };
        let mut bindings = BTreeSet::new();
        let first = open + 1;
        if let Some(name) = ident(&tokens, first)
            && !KEYWORDS.contains(&name)
            && name != "Self"
        {
            bindings.insert(name.to_string());
        }
        bindings
    }

    fn bindings_calling_owner_before_assertion(
        &self,
        test: &TestSummary,
        read_line: usize,
    ) -> BTreeSet<String> {
        let masked = mask_comments_and_strings(&test.body);
        let ident = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
        let needle = format!(".{}(", self.owner_name);
        let mut bindings = BTreeSet::new();
        for (at, _) in masked.match_indices(&needle) {
            if !masked[..at]
                .chars()
                .next_back()
                .is_some_and(|before| ident(before) || before == '.')
            {
                continue;
            }
            let prefix = masked[..at].trim_end();
            let binding = prefix
                .rsplit_once(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
                .map_or(prefix, |(_, name)| name)
                .trim();
            if binding.is_empty() || binding == "Self" {
                continue;
            }
            if super::reveal::owner_call_precedes_read(
                &test.body,
                test.start_line,
                binding,
                &self.owner_name,
                read_line,
                None,
            ) {
                bindings.insert(binding.to_string());
            }
        }
        let self_needle = format!("self.{}(", self.owner_name);
        if masked.contains(&self_needle)
            && super::reveal::owner_call_precedes_read(
                &test.body,
                test.start_line,
                "self",
                &self.owner_name,
                read_line,
                None,
            )
        {
            bindings.insert("self".to_string());
        }
        bindings
    }

    /// Whether the test calls a `&mut self` reader (`inv.reorder()`,
    /// `Inventory::reorder(&mut inv)`). The owner may be reached indirectly,
    /// so call order is not established and any such call admits.
    fn calls_mutating_reader(&self, test_body: &[Tok]) -> bool {
        test_body.iter().enumerate().any(|(index, token)| {
            matches!(token, Tok::Ident(name) if self.mutating_readers.contains(name))
                && index > 0
                && (punct(test_body, index - 1, '.') || punct(test_body, index - 1, ':'))
                && punct(test_body, index + 1, '(')
        })
    }

    fn may_carry(&self, tokens: &[Tok], test_body: &TestBody, depth: usize) -> bool {
        for (index, token) in tokens.iter().enumerate() {
            let Tok::Ident(name) = token else { continue };
            let name = name.as_str();
            if index > 0 && punct(tokens, index - 1, '.') {
                if punct(tokens, index + 1, '(') {
                    // A method: readers carry; a name defined on another
                    // type or in a trait may read; std/derive methods are
                    // decided at their receiver.
                    if self.reader_methods.contains(name)
                        || (self.any_method.contains(name)
                            && !self.non_reader_methods.contains(name))
                    {
                        return true;
                    }
                } else if self.written_fields.contains(name)
                    && self.field_receiver_may_carry(tokens, index, test_body, depth)
                {
                    return true;
                }
                continue;
            }
            if name == self.self_ty || name == "Self" || name == "self" {
                return true;
            }
            if SHARED_HANDLES.contains(&name) {
                // A shared handle (`Rc::new(Sink::default())`) may alias
                // state the object also holds (#7046 review).
                return true;
            }
            if punct(tokens, index + 1, '(')
                && !KEYWORDS.contains(&name)
                && name.starts_with(|c: char| c.is_lowercase() || c == '_')
                && match path_root(tokens, index) {
                    // A workspace type's associated function
                    // (`Fixtures::stocked()`, `TestBed::with_inventory()`)
                    // may return a value holding the receiver; only std
                    // roots and std value types are decided by their
                    // arguments (#7046 review).
                    Some(root) => !STD_ROOTS.contains(&root) && !STD_VALUE_TYPES.contains(&root),
                    // A turbofish path (`Vec::<Event>::new()`) has no
                    // resolvable root but is path-qualified, not a free call
                    // (#7046 review).
                    None => !(index >= 2 && punct(tokens, index - 1, ':')),
                }
            {
                // A free or module-path function result is not provably
                // non-carrying: a fixture helper such as `setup()` returns
                // the receiver itself.
                return true;
            }
            if index > 0 && punct(tokens, index - 1, ':') {
                continue;
            }
            if punct(tokens, index + 1, '!') || punct(tokens, index + 1, ':') {
                // A macro name, a path root, or a struct field label.
                continue;
            }
            if is_screaming_case(name)
                && (punct(tokens, index + 1, '.') || punct(tokens, index + 1, '['))
            {
                // A static/const root read (`*LOG.lock()`, `TABLE[0]`) may
                // observe state the callee wrote through a missed hand-off (#7070).
                return true;
            }
            if KEYWORDS.contains(&name)
                || name.starts_with(|c: char| c.is_uppercase() || c.is_ascii_digit())
                || punct(tokens, index + 1, '(')
            {
                continue;
            }
            // A binding root. A resolved non-reading method call on it yields
            // a value that cannot hold the written fields.
            if punct(tokens, index + 1, '.')
                && let Some(method) = ident(tokens, index + 2)
                && punct(tokens, index + 3, '(')
                && self.non_reader_methods.contains(method)
            {
                continue;
            }
            if punct(tokens, index + 1, '.')
                && ident(tokens, index + 2).is_some_and(|field| self.self_fields.contains(field))
                && !punct(tokens, index + 3, '(')
            {
                // A field of the self type read on the binding: decided at
                // the field token. Any other field (`app.inventory`) may hold
                // the receiver, so the binding itself is resolved below
                // (#7046 review).
                continue;
            }
            if depth >= MAX_BINDING_DEPTH {
                return true;
            }
            let Some((annotation, initializer)) = test_body.single_let_initializer(name) else {
                return true;
            };
            if annotation
                .iter()
                .any(|token| matches!(token, Tok::Ident(ty) if *ty == self.self_ty || ty == "Self"))
            {
                // `let inv: Inventory = Default::default()` holds the receiver type.
                return true;
            }
            if initializer.iter().enumerate().any(|(at, token)| {
                matches!(token, Tok::Ident(_)) && punct(initializer, at + 1, '!')
            }) {
                // A macro initializer (`format!("{inv:?}")`) may capture the
                // receiver inside a string the tokenizer masks (#7046
                // review).
                return true;
            }
            if self.may_carry(initializer, test_body, depth + 1) {
                return true;
            }
        }
        false
    }

    /// Whether the receiver of a written-field read `root.field` (the field
    /// token at `index`) may hold the callee's receiver. A field name is no
    /// identity: `o.log` on `let o = Other { .. }` reads another value's
    /// field of the same name (#19159). Only a plain let-bound root is
    /// resolved, through the same initializer reading as a binding root; a
    /// chained, path, `self` or unresolved receiver may carry.
    fn field_receiver_may_carry(
        &self,
        tokens: &[Tok],
        index: usize,
        test_body: &TestBody,
        depth: usize,
    ) -> bool {
        let Some(root_at) = index.checked_sub(2) else {
            return true;
        };
        let Some(root) = ident(tokens, root_at) else {
            return true;
        };
        if root_at > 0 && (punct(tokens, root_at - 1, '.') || punct(tokens, root_at - 1, ':')) {
            return true;
        }
        if root == self.self_ty
            || root == "Self"
            || root == "self"
            || KEYWORDS.contains(&root)
            || !root.starts_with(|c: char| c.is_lowercase() || c == '_')
            || depth >= MAX_BINDING_DEPTH
        {
            return true;
        }
        let Some((annotation, initializer)) = test_body.single_let_initializer(root) else {
            return true;
        };
        if annotation
            .iter()
            .any(|token| matches!(token, Tok::Ident(ty) if *ty == self.self_ty || ty == "Self"))
        {
            return true;
        }
        // A macro may capture the receiver inside a string the tokenizer
        // masks (`format!("{s:?}")`); `vec!` arguments are ordinary tokens
        // that the initializer reading below scans.
        if initializer.iter().enumerate().any(|(at, token)| {
            matches!(token, Tok::Ident(name) if name != "vec") && punct(initializer, at + 1, '!')
        }) {
            return true;
        }
        self.may_carry(initializer, test_body, depth + 1)
    }
}

/// All-uppercase ASCII identifier with at least one letter (`LOG`, `TABLE`).
fn is_screaming_case(name: &str) -> bool {
    !name.is_empty()
        && name.chars().any(|ch| ch.is_ascii_alphabetic())
        && name
            .chars()
            .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')
}

/// Resolve the callee whose effect state the carrier bounds.
fn resolve_effect_callee<'a>(
    expression: &str,
    owner: &FunctionSummary,
    self_ty: &str,
    index: &'a RustIndex,
    methods: &SelfTypeMethods<'a>,
) -> Option<(&'a FunctionSummary, String)> {
    if let Some(name) = self_call_name(expression) {
        let callee = methods.resolve(&name)?;
        return Some((callee, name));
    }
    let (name, module_path) = free_self_argument_call(expression)?;
    // A local binding cannot shadow a path-qualified call (#6753 review).
    if module_path.is_empty() && owner_shadows_name(owner, &name) {
        return None;
    }
    // A `use .. as name` alias may name another function than the only
    // definition called `name`, so the name is no identity (#6753 review).
    // A plain text search: a comment or a longer name only refuses more.
    let alias = format!("as {name}");
    if index
        .files()
        .values()
        .any(|facts| facts.data().source.contains(&alias))
    {
        return None;
    }
    let callee = resolve_free_mut_self_callee(&name, self_ty, index, methods)?;
    if !module_path.is_empty() && !path_names_callee_module(&module_path, callee, &name, index) {
        return None;
    }
    Some((callee, name))
}

/// Whether the owner declares a local `name` (a `let` binding, closure
/// parameter or nested `fn`) that a bare call could mean instead of the
/// workspace function.
fn owner_shadows_name(owner: &FunctionSummary, name: &str) -> bool {
    let Some((signature, body)) = split_signature(owner) else {
        return true;
    };
    let declares = |tokens: &[Tok]| {
        tokens.iter().enumerate().any(|(at, token)| {
            matches!(token, Tok::Ident(found) if found == name)
                && (at > 0
                    && matches!(
                        tokens.get(at - 1),
                        Some(Tok::Ident(prev)) if prev == "let" || prev == "mut" || prev == "fn"
                    )
                    || punct(tokens, at + 1, '|')
                    || (at > 0 && punct(tokens, at - 1, '|')))
        })
    };
    declares(&body) || declares(&signature)
}

/// Whether the qualifying path of `module::callee(..)` names the module that
/// defines the resolved callee, so a same-named function in another crate or
/// module is not credited (no function of any kind may share the name).
fn path_names_callee_module(
    module_path: &[String],
    callee: &FunctionSummary,
    name: &str,
    index: &RustIndex,
) -> bool {
    let Some(root) = module_path.first() else {
        return false;
    };
    // `Self::`, `Type::` and trait paths are associated functions.
    if root.starts_with(|c: char| c.is_uppercase()) || STD_ROOTS.contains(&root.as_str()) {
        return false;
    }
    if index
        .functions()
        .iter()
        .any(|function| function.name == name && function.id.0 != callee.id.0)
    {
        return false;
    }
    let Some(module) = module_path.last() else {
        return false;
    };
    if matches!(module.as_str(), "crate" | "self" | "super") {
        return module_path.len() == 1;
    }
    let stem = callee.file.file_stem().and_then(|stem| stem.to_str());
    let dir = callee
        .file
        .parent()
        .and_then(|parent| parent.file_name())
        .and_then(|dir| dir.to_str());
    let file_module = match stem {
        Some("mod" | "lib" | "main") => dir,
        other => other,
    };
    if file_module == Some(module.as_str()) {
        return true;
    }
    // An inline `mod module { .. }` in the callee's own file.
    index.files().get(&callee.file).is_some_and(|facts| {
        let tokens = tokenize(&facts.source);
        tokens.windows(3).any(|window| {
            window[0] == Tok::Ident("mod".to_string())
                && window[1] == Tok::Ident(module.clone())
                && window[2] == Tok::Punct('{')
        })
    })
}

/// `(callee, module path)` for an expression that is exactly
/// `callee(self)`, `callee(&mut *self, ..)` or `module::callee(self, ..)`.
fn free_self_argument_call(expression: &str) -> Option<(String, Vec<String>)> {
    let trimmed = expression.trim().trim_end_matches(';').trim_end();
    let tokens = tokenize(trimmed);
    let mut index = 0;
    let mut path = Vec::new();
    loop {
        let segment = ident(&tokens, index)?;
        // `self.callee(..)` is a method call; `self::callee(..)` is a path.
        if segment == "self" && index == 0 && !punct(&tokens, index + 1, ':') {
            return None;
        }
        if punct(&tokens, index + 1, ':') && punct(&tokens, index + 2, ':') {
            path.push(segment.to_string());
            index += 3;
            continue;
        }
        if !punct(&tokens, index + 1, '(') {
            return None;
        }
        let close = matching_close(&tokens, index + 1)?;
        if close + 1 != tokens.len() {
            return None;
        }
        let args = &tokens[index + 2..close];
        return first_arg_is_receiver(args).then(|| (segment.to_string(), path));
    }
}

/// The owner's receiver use after the probe call (the call's own tokens,
/// such as `&mut self.low`, are not counted): only a later read can carry
/// the call's write into another field within one invocation. In an owner
/// with a loop an earlier read may run after the call too, so the whole body
/// apart from the call counts. `None` when the owner has no parsable body or
/// the call is not found in it.
fn owner_field_use_outside(owner: &FunctionSummary, expression: &str) -> Option<FieldUse> {
    let (_, body) = split_signature(owner)?;
    let call = tokenize(expression.trim().trim_end_matches(';').trim_end());
    if call.is_empty() {
        return None;
    }
    let at = body
        .windows(call.len())
        .position(|window| window == call.as_slice())?;
    let loops = body.iter().any(|token| {
        matches!(token, Tok::Ident(word) if matches!(word.as_str(), "loop" | "while" | "for"))
    });
    let mut rest = if loops {
        body[..at].to_vec()
    } else {
        Vec::new()
    };
    rest.extend_from_slice(&body[at + call.len()..]);
    Some(scan_field_use(&rest, "self"))
}

/// Whether the expression is a non-method call that lends the receiver for
/// mutation: a bare `self` argument, `&mut self`, `&mut *self` or
/// `&mut self.field`, anywhere in its argument list.
fn hands_receiver_mutably(expression: &str) -> bool {
    receiver_lends(expression).is_some_and(|lends| !lends.is_empty())
}

/// The fields a call lends when every receiver lend is `&mut self.field`
/// (`None` when it lends the whole receiver or is no lending call).
fn lent_receiver_fields(expression: &str) -> Option<BTreeSet<String>> {
    let lends = receiver_lends(expression)?;
    if lends.is_empty() {
        return None;
    }
    lends.into_iter().collect()
}

/// Every receiver lend of a non-method call: `Some(field)` for
/// `&mut self.field` and `None` for the whole receiver (`self`, `&mut self`,
/// `&mut *self`, `&mut self.method()`). `None` overall for no call.
fn receiver_lends(expression: &str) -> Option<Vec<Option<String>>> {
    let trimmed = expression.trim().trim_end_matches(';').trim_end();
    let tokens = tokenize(trimmed);
    let method_on_self = ident(&tokens, 0) == Some("self") && !punct(&tokens, 1, ':');
    if method_on_self || tokens.contains(&Tok::Punct('?')) {
        return None;
    }
    let open = tokens.iter().position(|token| *token == Tok::Punct('('))?;
    if open == 0 || !matches!(tokens.first(), Some(Tok::Ident(_))) {
        return None;
    }
    // A method on another binding (`sink.record(self)`) is not a free
    // function and its receiver's own state may record the effect; a
    // turbofish (`f::<T>(self)`) or macro wrapper (`dbg!(f(self))`) still is
    // a free call (#6753 review).
    if tokens[..open].contains(&Tok::Punct('.')) {
        return None;
    }
    let mut lends = Vec::new();
    for (at, token) in tokens.iter().enumerate().skip(open + 1) {
        if *token != Tok::Ident("self".to_string()) {
            continue;
        }
        let mut before = at;
        while before > 0 && punct(&tokens, before - 1, '*') {
            before -= 1;
        }
        let borrowed_mut = before >= 2
            && ident(&tokens, before - 1) == Some("mut")
            && punct(&tokens, before - 2, '&');
        let bare = before > 0
            && (punct(&tokens, before - 1, '(') || punct(&tokens, before - 1, ','))
            && (punct(&tokens, at + 1, ',') || punct(&tokens, at + 1, ')'));
        if bare {
            lends.push(None);
        } else if borrowed_mut {
            let field = (punct(&tokens, at + 1, '.') && !punct(&tokens, at + 3, '('))
                .then(|| ident(&tokens, at + 2))
                .flatten()
                .map(str::to_string);
            lends.push(field);
        }
    }
    Some(lends)
}

/// Whether the first argument is the receiver itself: `self`, `&mut self` or
/// `&mut *self`, followed by `,` or the end of the arguments.
fn first_arg_is_receiver(args: &[Tok]) -> bool {
    let mut at = 0;
    if punct(args, at, '&') && ident(args, at + 1) == Some("mut") {
        at += 2;
        if punct(args, at, '*') {
            at += 1;
        }
    }
    ident(args, at) == Some("self") && (at + 1 == args.len() || punct(args, at + 1, ','))
}

fn resolve_free_mut_self_callee<'a>(
    name: &str,
    self_ty: &str,
    index: &'a RustIndex,
    methods: &SelfTypeMethods<'a>,
) -> Option<&'a FunctionSummary> {
    if methods.is_contested(name) {
        return None;
    }
    let candidates: Vec<_> = index
        .functions()
        .iter()
        .filter(|function| {
            function.name == name
                && !function.item.has_self_param
                && matches!(
                    function.item.container,
                    FunctionContainer::Free | FunctionContainer::Unknown
                )
        })
        .collect();
    match candidates.as_slice() {
        [only] => {
            let (signature, _) = split_signature(only)?;
            (free_fn_takes_mut_self(&signature, self_ty) && fn_signature_has_no_return(&signature))
                .then_some(*only)
        }
        _ => None,
    }
}

/// Whether the first parameter of a free `fn` is `&mut` of the owner's self type.
fn free_fn_takes_mut_self(signature: &[Tok], self_ty: &str) -> bool {
    let Some(base) = base_type_name(self_ty) else {
        return false;
    };
    let Some(open) = signature.iter().position(|token| *token == Tok::Punct('(')) else {
        return false;
    };
    let index = open + 1;
    if punct(signature, index, ')') {
        return false;
    }
    let mut depth = 0isize;
    let mut end = index;
    while let Some(token) = signature.get(end) {
        match token {
            Tok::Punct('(' | '[' | '<') => depth += 1,
            Tok::Punct(')' | ']' | '>') if depth == 0 => break,
            Tok::Punct(')' | ']' | '>') => depth -= 1,
            Tok::Punct(',') if depth == 0 => break,
            _ => {}
        }
        end += 1;
    }
    let param = &signature[index..end];
    let mut_borrow = param
        .windows(2)
        .any(|pair| pair[0] == Tok::Punct('&') && pair[1] == Tok::Ident("mut".to_string()));
    let names_type = param
        .iter()
        .any(|token| matches!(token, Tok::Ident(name) if name == base));
    mut_borrow && names_type
}

fn fn_signature_has_no_return(signature: &[Tok]) -> bool {
    !signature
        .iter()
        .enumerate()
        .any(|(index, _)| punct(signature, index, '-') && punct(signature, index + 1, '>'))
}

/// `callee` for an expression that is exactly `self.callee(args)`.
fn self_call_name(expression: &str) -> Option<String> {
    let trimmed = expression.trim().trim_end_matches(';').trim_end();
    let tokens = tokenize(trimmed);
    if ident(&tokens, 0) != Some("self") || !punct(&tokens, 1, '.') || !punct(&tokens, 3, '(') {
        return None;
    }
    let name = ident(&tokens, 2)?;
    if matching_close(&tokens, 3)? + 1 != tokens.len() {
        return None;
    }
    let args = &tokens[4..tokens.len() - 1];
    let mutable_borrow = args
        .windows(2)
        .any(|pair| pair[0] == Tok::Punct('&') && pair[1] == Tok::Ident("mut".to_string()));
    (!mutable_borrow).then(|| name.to_string())
}

/// A `mut self` receiver (`&mut self`, `mut self`, `self: &mut Self`).
fn takes_mut_self(signature: &[Tok]) -> bool {
    signature.iter().enumerate().any(|(index, token)| {
        *token == Tok::Ident("mut".to_string()) && ident(signature, index + 1) == Some("self")
    }) || signature.windows(4).any(|window| {
        window[0] == Tok::Ident("self".to_string())
            && window[1] == Tok::Punct(':')
            && window[2] == Tok::Punct('&')
            && window[3] == Tok::Ident("mut".to_string())
    })
}

/// `&mut self` receiver, no `&mut` parameter, no `->`. A by-value
/// `mut self` receiver is refused: the gate names a borrowed receiver only.
fn mut_self_without_return(signature: &[Tok]) -> bool {
    let mut mut_self = false;
    for (index, token) in signature.iter().enumerate() {
        if *token == Tok::Ident("mut".to_string()) {
            let borrowed = index > 0 && punct(signature, index - 1, '&');
            if ident(signature, index + 1) == Some("self") && borrowed {
                mut_self = true;
            } else if borrowed {
                return false;
            }
        }
        if punct(signature, index, '-') && punct(signature, index + 1, '>') {
            return false;
        }
    }
    mut_self
}

fn owner_bare_self_only_hands_to_callee(owner: &FunctionSummary, callee_name: &str) -> bool {
    let (_, body) = match split_signature(owner) {
        Some(parts) => parts,
        None => return false,
    };
    for (index, token) in body.iter().enumerate() {
        if !matches!(token, Tok::Ident(name) if name == "self")
            || punct(&body, index + 1, '.')
            || (punct(&body, index + 1, ':') && punct(&body, index + 2, ':'))
        {
            continue;
        }
        if !self_argument_hands_to_callee(&body, index, callee_name) {
            return false;
        }
    }
    true
}

/// Whether `self` at `index` is the first argument of `callee_name(..)`.
fn self_argument_hands_to_callee(body: &[Tok], index: usize, callee_name: &str) -> bool {
    let Some(open) = enclosing_call_open(body, index) else {
        return false;
    };
    if open == 0 || ident(body, open - 1) != Some(callee_name) {
        return false;
    }
    let Some(close) = matching_close(body, open) else {
        return false;
    };
    first_arg_is_receiver(&body[open + 1..close])
}

fn transitive_writes(
    callee: &FunctionSummary,
    methods: &SelfTypeMethods<'_>,
) -> Option<BTreeSet<String>> {
    let mut written = BTreeSet::new();
    let mut visited = BTreeSet::new();
    let mut pending = vec![(callee, 0usize)];
    while let Some((function, depth)) = pending.pop() {
        if !visited.insert(function.id.0.clone()) {
            continue;
        }
        if depth > MAX_DEPTH {
            return None;
        }
        let uses = function_field_use(function)?;
        if uses.whole_self || uses.opaque {
            return None;
        }
        written.extend(uses.writes);
        for call in &uses.self_calls {
            pending.push((methods.resolve(call)?, depth + 1));
        }
    }
    Some(written)
}

/// Self-type method names whose body reads a written field, passes the
/// whole receiver, or calls a reader or an unresolved self method.
fn reader_methods(methods: &SelfTypeMethods<'_>, written: &BTreeSet<String>) -> BTreeSet<String> {
    let mut direct = BTreeMap::new();
    for (name, definitions) in methods.by_name {
        for definition in definitions {
            let uses = function_field_use(definition);
            direct
                .entry((*name).to_string())
                .or_insert_with(Vec::new)
                .push(uses);
        }
    }
    let mut readers: BTreeSet<String> = BTreeSet::new();
    loop {
        let mut changed = false;
        for (name, definitions) in &direct {
            if readers.contains(name) {
                continue;
            }
            let reads = definitions.iter().any(|uses| match uses {
                None => true,
                Some(uses) => {
                    uses.whole_self
                        || uses.reads.iter().any(|field| written.contains(field))
                        || uses
                            .self_calls
                            .iter()
                            .any(|call| readers.contains(call) || methods.resolve(call).is_none())
                }
            });
            if reads {
                readers.insert(name.clone());
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    readers
}

/// Path roots whose functions are std library calls, decided by their
/// arguments rather than treated as fixture helpers.
/// Std types whose methods and operators on a field stay in the object.
const STD_FIELD_TYPES: &[&str] = &[
    "BTreeMap",
    "BTreeSet",
    "BinaryHeap",
    "HashMap",
    "HashSet",
    "Option",
    "Vec",
    "VecDeque",
    "collections",
    "std",
    "alloc",
];

const STD_ROOTS: &[&str] = &[
    "std", "core", "alloc", "u8", "u16", "u32", "u64", "u128", "i8", "i16", "i32", "i64", "i128",
    "usize", "isize", "f32", "f64", "bool", "char", "str", "String",
];

/// The segments before `name` in the `a::b::name` path ending at `index`.
fn path_segments(tokens: &[Tok], index: usize) -> Vec<&str> {
    let mut segments = Vec::new();
    let mut cursor = index;
    while cursor >= 3 && punct(tokens, cursor - 1, ':') && punct(tokens, cursor - 2, ':') {
        let Some(segment) = ident(tokens, cursor - 3) else {
            break;
        };
        segments.push(segment);
        cursor -= 3;
    }
    segments
}

/// The leftmost segment of the `a::b::name` path ending at `index`, or `None`
/// when `name` is not path-qualified.
fn path_root(tokens: &[Tok], index: usize) -> Option<&str> {
    let mut root = None;
    let mut cursor = index;
    while cursor >= 3 && punct(tokens, cursor - 1, ':') && punct(tokens, cursor - 2, ':') {
        let Some(segment) = ident(tokens, cursor - 3) else {
            break;
        };
        root = Some(segment);
        cursor -= 3;
    }
    root
}

/// Identifiers captured inline by a format string (`"{inv}"`, `"{inv:?}"`).
/// `{{` is an escaped brace, not a capture.
fn inline_format_captures(text: &str) -> Vec<String> {
    let masked = mask_comments_and_strings(text);
    let (raw, masked) = (text.as_bytes(), masked.as_bytes());
    if raw.len() != masked.len() {
        return Vec::new();
    }
    let mut captures = Vec::new();
    let mut index = 0;
    while index < raw.len() {
        if raw[index] == b'{' && masked[index] != b'{' {
            if raw.get(index + 1) == Some(&b'{') {
                index += 2;
                continue;
            }
            let start = index + 1;
            let mut end = start;
            while end < raw.len() && (raw[end].is_ascii_alphanumeric() || raw[end] == b'_') {
                end += 1;
            }
            if end > start && !raw[start].is_ascii_digit() {
                captures.push(String::from_utf8_lossy(&raw[start..end]).into_owned());
            }
            index = end.max(index + 1);
            continue;
        }
        index += 1;
    }
    captures
}

#[cfg(test)]
mod tests;
