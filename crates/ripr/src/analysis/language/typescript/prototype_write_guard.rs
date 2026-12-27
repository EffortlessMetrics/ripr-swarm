//! Prototype writes that name no member (#18227).
//!
//! A test file can replace a class method without writing `X.prototype.m =`:
//! `Object.defineProperty(X.prototype, 'm', ...)`, `Object.assign(X.prototype,
//! ...)`, `Reflect.set(X.prototype, ...)`, a spy through an alias, a computed
//! key (`p[k] = ...`), `Object.setPrototypeOf(inst, ...)` or
//! `inst.__proto__ = ...`. [`prototype_written_dynamically`] recognises the
//! *shape* of such a write on the raw text (comments and strings included, so
//! it can only withhold):
//!
//! - a call whose first argument is prototype-shaped and which takes a second
//!   argument (`<Ident>.prototype`, `Object.getPrototypeOf(..)`, `.__proto__`,
//!   or a local aliasing one of them), whatever the callee is called;
//! - an index write whose base is prototype-shaped (`p[k] = ..`);
//! - an assignment to `X.prototype` itself or to its `constructor`;
//! - any `setPrototypeOf(` call, any `.__proto__` assignment, and a
//!   destructuring that binds `prototype`.
//!
//! The word `prototype` alone, `Array.prototype.slice.call(..)`,
//! `Object.assign({}, o)`, `const [a, b] = x` and `arr[i] = v` are not writes.

use std::cell::RefCell;
use std::collections::BTreeMap;

use super::related_tests::is_javascript_identifier_char;

const MAX_ARGUMENT_BYTES: usize = 8192;

/// Callees whose first argument may be a prototype without writing to it,
/// spelled with the intrinsic receiver they must be called through. A bare or
/// aliased name is never exempt: `const create = Object.assign; create(P, ..)`
/// writes `P` (#18322).
const READ_ONLY_CALLEES: [&str; 13] = [
    "Object.create",
    "Object.getOwnPropertyDescriptor",
    "Object.getOwnPropertyDescriptors",
    "Object.getOwnPropertyNames",
    "Object.hasOwn",
    "assert.strictEqual",
    "assert.deepStrictEqual",
    "assert.equal",
    "assert.deepEqual",
    "assert.notStrictEqual",
    "assert.strict.strictEqual",
    "assert.strict.equal",
    "assert.strict.deepEqual",
];

/// Module specifiers that bind `assert` to Node's assertion module.
const ASSERT_MODULES: [&str; 4] = [
    "assert",
    "node:assert",
    "assert/strict",
    "node:assert/strict",
];

/// `true` when `source` writes members through a prototype-shaped target in a
/// form that names no member.
#[cfg(test)]
pub(crate) fn prototype_written_dynamically(source: &str) -> bool {
    prototype_writes(source).dynamic
}

/// One whole-`source` question about a name ([`receiver_rebound`],
/// [`declared_constructor_or_import`]), answered once per name for one scan
/// ([`prototype_writes`] or [`source_prototype_member_writes`]).
///
/// A scan asks the question at every call or member write it visits, and
/// each answer may read the whole source, so a bundled file with thousands of
/// `Object.create(` calls read its megabytes once per call. The answer
/// depends on `source` and the name alone, so the first one stands for the
/// scan.
struct NameAnswers<'s> {
    source: &'s str,
    ask: fn(&str, &str) -> bool,
    seen: RefCell<BTreeMap<String, bool>>,
}

impl<'s> NameAnswers<'s> {
    fn new(source: &'s str, ask: fn(&str, &str) -> bool) -> Self {
        Self {
            source,
            ask,
            seen: RefCell::new(BTreeMap::new()),
        }
    }

    fn answer(&self, name: &str) -> bool {
        if let Some(known) = self.seen.borrow().get(name) {
            return *known;
        }
        #[cfg(test)]
        WHOLE_SOURCE_NAME_READS.with(|reads| reads.set(reads.get() + 1));
        let answer = (self.ask)(self.source, name);
        self.seen.borrow_mut().insert(name.to_string(), answer);
        answer
    }
}

#[cfg(test)]
thread_local! {
    /// Whole-source name questions this thread has computed (not served from
    /// a scan's [`NameAnswers`]).
    pub(crate) static WHOLE_SOURCE_NAME_READS: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// Members written through a prototype-shaped target in `source`.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct PrototypeWrites {
    /// A write that names no member (an object of members, a variable or
    /// computed key, an assignment to the prototype itself), so any method
    /// may be replaced.
    pub(crate) dynamic: bool,
    /// Members named by a string-literal key (`spyOn(X.prototype, 'm')`,
    /// `Object.defineProperty(X.prototype, 'm', ..)`, `p['m'] = ..`). Only
    /// these methods are replaced (#18840 review: spying on `other` must not
    /// withhold `first`).
    pub(crate) named: Vec<String>,
}

/// The prototype writes `source` makes.
pub(crate) fn prototype_writes(source: &str) -> PrototypeWrites {
    let mut writes = PrototypeWrites::default();
    // `getPrototypeOf` is spelled with a capital P, so `prototype` alone
    // would skip `Object.assign(Object.getPrototypeOf(x), ..)`.
    if !["prototype", "__proto__", "setPrototypeOf", "getPrototypeOf"]
        .iter()
        .any(|word| source.contains(word))
    {
        return writes;
    }
    let aliases = prototype_aliases(source);
    let rebound = NameAnswers::new(source, receiver_rebound);
    // Both scans run so every named member is collected.
    let called = prototype_passed_to_call(source, &rebound, &aliases, &mut writes.named);
    let indexed = prototype_index_written(source, &aliases, &mut writes.named);
    writes.dynamic = called
        || indexed
        || setprototypeof_called(source)
        || proto_assigned(source)
        || prototype_destructured(source)
        || prototype_assigned(source, &aliases);
    writes
}

/// The members a class's own source file may replace on a prototype in a
/// form `overwritten_methods::top_level_replaced_members` does not read
/// (#19460, #19486): `Object.assign(X.prototype, {...})`, `X.prototype[k] =
/// ...`, `Object.getPrototypeOf(x)[k] = ...`, a destructured `prototype`, a
/// prototype handed to other code (`patch(X.prototype)`, `[X.prototype]`),
/// and a member written on any prototype-shaped base (`p.total = ...`
/// through an alias, `C.prototype.total = ...` on a parameter,
/// `x.__proto__.total = ...`, `x.constructor.prototype.total = ...`;
/// recorded by name).
///
/// Narrower than [`prototype_writes`], because source files re-parent
/// objects without replacing a method: a bare `setPrototypeOf(..)` call
/// (`Object.setPrototypeOf(this, new.target.prototype)` in an `Error`
/// subclass) and a `__proto__` assignment are not member writes, and an
/// assignment to a class's `prototype` property itself does nothing (the
/// property is not writable).
pub(crate) fn source_prototype_member_writes(source: &str) -> PrototypeWrites {
    let mut writes = PrototypeWrites::default();
    if !["prototype", "__proto__", "getPrototypeOf"]
        .iter()
        .any(|word| source.contains(word))
    {
        return writes;
    }
    let aliases = prototype_aliases(source);
    let rebound = NameAnswers::new(source, receiver_rebound);
    let called = prototype_passed_to_call(source, &rebound, &aliases, &mut writes.named);
    let indexed = prototype_index_written(source, &aliases, &mut writes.named);
    prototype_members_written(source, &aliases, &mut writes.named);
    writes.dynamic = called
        || indexed
        || prototype_destructured(source)
        || prototype_escapes(source, &rebound, &aliases);
    writes
}

/// Pushes `NAME` for every `<prototype-shaped>.NAME = ...` (any assignment
/// form): through an alias (`p.NAME`), a prototype of any base the file
/// does not declare by name (`C.prototype.NAME` with `C` a parameter,
/// `new X().constructor.prototype.NAME`), `x.__proto__.NAME` and
/// `Object.getPrototypeOf(x).NAME` (#19486). The base may sit in any scope,
/// so a write inside a function body counts.
fn prototype_members_written(source: &str, aliases: &[String], named: &mut Vec<String>) {
    let declared = NameAnswers::new(source, declared_constructor_or_import);
    for (idx, _) in source.match_indices('.') {
        let rest = &source[idx + 1..];
        let name_len: usize = rest
            .chars()
            .take_while(|ch| is_javascript_identifier_char(*ch))
            .map(char::len_utf8)
            .sum();
        if name_len == 0 || !assignment_follows(&rest[name_len..]) {
            continue;
        }
        let base = base_expression(&source[..idx]);
        if prototype_shaped(base, aliases) && !declared_name_prototype(&declared, base) {
            named.push(rest[..name_len].to_string());
        }
    }
}

/// `true` when `base` is `NAME.prototype` (also under a cast,
/// `(NAME.prototype as any)`) and the file declares `NAME` as a class or a
/// function, or imports it. `overwritten_methods::top_level_replaced_members`
/// reads that statement for a class (and keeps a wrap of the original,
/// `Cart.prototype.total = wrap(Cart.prototype.total)`), and
/// `prototype_methods` owns it for a constructor function, so this scan
/// leaves it to them. A `var`/`let`/`const` name may alias the class
/// (`var C = Negotiator; C.prototype.first = ...`), so it is not exempt.
fn declared_name_prototype(declared: &NameAnswers<'_>, base: &str) -> bool {
    let base = base.trim_start_matches('(');
    let base = base.split(" as ").next().unwrap_or(base);
    let base = base.trim_end_matches(')').trim();
    base.strip_suffix(".prototype").is_some_and(|name| {
        !name.is_empty() && name.chars().all(is_javascript_identifier_char) && declared.answer(name)
    })
}

/// `true` when `source` has `class NAME`, `function NAME` or an `import`
/// that binds `NAME`.
fn declared_constructor_or_import(source: &str, name: &str) -> bool {
    for keyword in ["function ", "class "] {
        let key = format!("{keyword}{name}");
        for (idx, _) in source.match_indices(&key) {
            let bounded_before = !source[..idx]
                .chars()
                .next_back()
                .is_some_and(|ch| is_javascript_identifier_char(ch) || ch == '.');
            let bounded_after = !source[idx + key.len()..]
                .chars()
                .next()
                .is_some_and(is_javascript_identifier_char);
            if bounded_before && bounded_after {
                return true;
            }
        }
    }
    source.match_indices("import ").any(|(idx, _)| {
        let statement = &source[idx..];
        let end = statement.find([';', '\n']).unwrap_or(statement.len());
        statement[..end]
            .split(|ch: char| !is_javascript_identifier_char(ch))
            .any(|token| token == name)
    })
}

/// Callees that take a prototype and hand it to no code that could write one
/// of its members, spelled with their intrinsic receiver. `setPrototypeOf`
/// re-parents its target and leaves both objects' own members alone;
/// `Object.assign` reads every argument after the first.
const NON_WRITING_CALLEES: [&str; 16] = [
    "Object.keys",
    "Object.values",
    "Object.entries",
    "Object.getOwnPropertySymbols",
    "Object.getPrototypeOf",
    "Reflect.getPrototypeOf",
    "Reflect.ownKeys",
    "Object.isFrozen",
    "Object.isSealed",
    "Object.isExtensible",
    "Object.freeze",
    "Object.seal",
    "Object.preventExtensions",
    "Object.setPrototypeOf",
    "Reflect.setPrototypeOf",
    "Object.assign",
];

/// Words that precede a parenthesised expression without calling anything.
const NON_CALL_KEYWORDS: [&str; 19] = [
    "function",
    "if",
    "while",
    "for",
    "switch",
    "with",
    "return",
    "typeof",
    "void",
    "await",
    "yield",
    "catch",
    "in",
    "of",
    "instanceof",
    "delete",
    "throw",
    "case",
    "else",
];

/// `true` when a prototype-shaped value is handed to code this scan does not
/// follow (#19486): a call argument that [`prototype_passed_to_call`] does
/// not read (the only argument, or any argument after the first:
/// `patch(X.prototype)`, `patch('m', X.prototype)`) or an array-literal
/// element (`[X.prototype].forEach(...)`). The receiving code may write any
/// member through its own parameter name. Calls of [`READ_ONLY_CALLEES`],
/// [`NON_WRITING_CALLEES`] and borrowed read-only methods are exempt.
fn prototype_escapes(source: &str, rebound: &NameAnswers<'_>, aliases: &[String]) -> bool {
    for (idx, open) in source.match_indices(['(', '[']) {
        let before = source[..idx].trim_end();
        let path_len: usize = before
            .chars()
            .rev()
            .take_while(|ch| is_javascript_identifier_char(*ch) || *ch == '.')
            .map(char::len_utf8)
            .sum();
        let path = &before[before.len() - path_len..];
        let after_value = before
            .chars()
            .next_back()
            .is_some_and(|ch| is_javascript_identifier_char(ch) || matches!(ch, ')' | ']' | '>'));
        let skip_first = if open == "[" {
            // An index (`a[i]`) is not an array literal; a keyword before
            // the bracket (`return [..]`) is.
            if after_value && !NON_CALL_KEYWORDS.contains(&path) {
                continue;
            }
            false
        } else {
            if !after_value
                || NON_CALL_KEYWORDS.contains(&path)
                || declares_function(&before[..before.len() - path_len])
                || (NON_WRITING_CALLEES.contains(&path) && !path_receiver_rebound(rebound, path))
                || read_only_intrinsic_call(rebound, before)
                || intrinsic_method_borrowed(rebound, before)
            {
                continue;
            }
            true
        };
        let inner = &source[idx + 1..];
        let close = if open == "[" { ']' } else { ')' };
        let Some(end) = matching_close_offset(inner, close) else {
            continue;
        };
        let items = top_level_items(&inner[..end]);
        // `prototype_passed_to_call` reads a prototype first argument that a
        // further argument follows (a named member or a dynamic write).
        let unread = if skip_first && items.len() > 1 {
            &items[1..]
        } else {
            &items[..]
        };
        // `typeof X.prototype` hands over a string.
        if unread.iter().any(|item| {
            !item.trim_start().starts_with("typeof ") && prototype_shaped(item, aliases)
        }) {
            return true;
        }
    }
    false
}

/// Byte offset in `inner` (the text after an opening bracket) of the `close`
/// that matches it, string-aware and within [`MAX_ARGUMENT_BYTES`].
fn matching_close_offset(inner: &str, close: char) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (offset, ch) in inner.char_indices() {
        if offset > MAX_ARGUMENT_BYTES {
            return None;
        }
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' | '`' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' if depth == 0 => return (ch == close).then_some(offset),
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// `true` when `before` (the text ahead of a name and its `(`) ends with the
/// `function` keyword, so the parentheses hold parameters.
fn declares_function(before: &str) -> bool {
    let before = before.trim_end().trim_end_matches('*').trim_end();
    before.strip_suffix("function").is_some_and(|head| {
        !head
            .chars()
            .next_back()
            .is_some_and(|ch| is_javascript_identifier_char(ch) || ch == '.')
    })
}

/// `true` when the receiver of the dotted `path` is bound locally.
fn path_receiver_rebound(rebound: &NameAnswers<'_>, path: &str) -> bool {
    path.split_once('.')
        .is_none_or(|(receiver, _)| rebound.answer(receiver))
}

/// The top-level comma-separated items of `text` (call arguments or array
/// elements).
fn top_level_items(text: &str) -> Vec<&str> {
    let mut items = Vec::new();
    let mut rest = text;
    while let Some(first) = first_argument(rest) {
        items.push(first);
        rest = &rest[first.len() + 1..];
    }
    items.push(rest);
    items
}

/// `true` for an expression that evaluates to a prototype object.
fn prototype_shaped(expr: &str, aliases: &[String]) -> bool {
    let mut text = expr.trim();
    loop {
        let before = text;
        text = text.trim().trim_end_matches('!').trim();
        // One whole group first, so `(p as any)` unwraps before its cast is
        // cut (#19486).
        if let Some(inner) = text.strip_prefix('(')
            && matching_close_offset(inner, ')') == Some(inner.len().saturating_sub(1))
        {
            text = inner[..inner.len() - 1].trim();
            continue;
        }
        if let Some((head, _)) = text.split_once(" as ") {
            text = head.trim();
        }
        if let Some(inner) = text.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
            text = inner.trim();
        }
        if text == before {
            break;
        }
    }
    if text.is_empty() {
        return false;
    }
    if aliases.iter().any(|alias| alias == text) {
        return true;
    }
    for call in ["Object.getPrototypeOf(", "Reflect.getPrototypeOf("] {
        if text.starts_with(call) {
            return true;
        }
    }
    for suffix in [
        ".prototype",
        ".__proto__",
        "['prototype']",
        "[\"prototype\"]",
    ] {
        if let Some(base) = text.strip_suffix(suffix) {
            return base
                .chars()
                .next_back()
                .is_some_and(|ch| is_javascript_identifier_char(ch) || ch == ')' || ch == ']');
        }
    }
    false
}

/// Locals declared as `const p = X.prototype;` (or another alias), to a fixed
/// point.
fn prototype_aliases(source: &str) -> Vec<String> {
    let mut aliases: Vec<String> = Vec::new();
    loop {
        let before = aliases.len();
        for keyword in ["const ", "let ", "var "] {
            for (idx, _) in source.match_indices(keyword) {
                if source[..idx]
                    .chars()
                    .next_back()
                    .is_some_and(is_javascript_identifier_char)
                {
                    continue;
                }
                let rest = &source[idx + keyword.len()..];
                let name_len: usize = rest
                    .chars()
                    .take_while(|ch| is_javascript_identifier_char(*ch))
                    .map(char::len_utf8)
                    .sum();
                if name_len == 0 {
                    continue;
                }
                let name = &rest[..name_len];
                // Skip an optional type annotation up to `=`.
                let after = rest[name_len..].trim_start();
                let Some(eq) = after.find('=') else { continue };
                if after[..eq].contains([';', '\n', '{'])
                    && !after[..eq].trim_start().starts_with(':')
                {
                    continue;
                }
                let value = &after[eq + 1..];
                if value.starts_with(['=', '>']) {
                    continue;
                }
                let end = value.find([';', '\n']).unwrap_or(value.len());
                if prototype_shaped(&value[..end], &aliases)
                    && !aliases.iter().any(|alias| alias == name)
                {
                    aliases.push(name.to_string());
                }
            }
        }
        late_prototype_aliases(source, &mut aliases);
        if aliases.len() == before {
            return aliases;
        }
    }
}

/// Adds every bare name assigned a prototype outside its declaration
/// (`var p; p = X.prototype;`, #19486). A member target (`this.p = ...`) is
/// not a local.
fn late_prototype_aliases(source: &str, aliases: &mut Vec<String>) {
    for (idx, _) in source.match_indices('=') {
        let value = &source[idx + 1..];
        if value.starts_with(['=', '>']) {
            continue;
        }
        let target = &source[..idx];
        if target
            .chars()
            .next_back()
            .is_some_and(|ch| "=!<>+-*/%&|^?".contains(ch))
        {
            continue;
        }
        let target = target.trim_end();
        let name_len: usize = target
            .chars()
            .rev()
            .take_while(|ch| is_javascript_identifier_char(*ch))
            .map(char::len_utf8)
            .sum();
        let (head, name) = target.split_at(target.len() - name_len);
        // `let p: Proto = X.prototype` names `p`, which the declaration scan
        // reads; `Proto` is its type.
        if name.is_empty() || head.trim_end().ends_with(['.', ':']) {
            continue;
        }
        let end = value.find([';', '\n']).unwrap_or(value.len());
        if prototype_shaped(&value[..end], aliases) && !aliases.iter().any(|alias| alias == name) {
            aliases.push(name.to_string());
        }
    }
}

fn setprototypeof_called(source: &str) -> bool {
    source
        .match_indices("setPrototypeOf")
        .any(|(idx, word)| source[idx + word.len()..].trim_start().starts_with('('))
}

/// `x.__proto__ = ...` (any assignment form).
fn proto_assigned(source: &str) -> bool {
    source
        .match_indices("__proto__")
        .any(|(idx, word)| assignment_follows(&source[idx + word.len()..]))
}

/// `const { prototype } = X` / `const { prototype: p } = X`.
fn prototype_destructured(source: &str) -> bool {
    source.match_indices('{').any(|(idx, _)| {
        let Some(end) = source[idx + 1..].find('}') else {
            return false;
        };
        let inner = &source[idx + 1..idx + 1 + end];
        let after = source[idx + 2 + end..].trim_start();
        after.starts_with('=')
            && !after.starts_with("==")
            && !after.starts_with("=>")
            && inner
                .split(|ch: char| !is_javascript_identifier_char(ch))
                .any(|token| token == "prototype")
    })
}

/// `X.prototype = ...`, `X.prototype.constructor = ...` and the same through
/// an alias.
fn prototype_assigned(source: &str, aliases: &[String]) -> bool {
    for (idx, _) in source.match_indices(".prototype") {
        let rest = &source[idx + ".prototype".len()..];
        if rest
            .chars()
            .next()
            .is_some_and(is_javascript_identifier_char)
        {
            continue;
        }
        if assignment_follows(rest) {
            return true;
        }
        if let Some(after) = rest.strip_prefix(".constructor")
            && assignment_follows(after)
        {
            return true;
        }
    }
    aliases.iter().any(|alias| {
        let key = format!("{alias}.constructor");
        source.match_indices(&key).any(|(idx, _)| {
            !source[..idx]
                .chars()
                .next_back()
                .is_some_and(|ch| is_javascript_identifier_char(ch) || ch == '.')
                && assignment_follows(&source[idx + key.len()..])
        })
    })
}

/// A call `callee(<prototype-shaped>, more...)`; the callee may be an alias
/// (`const spy = vi.spyOn; spy(P, 'm')`). A string-literal second argument
/// names the member, which is pushed to `named`; any other second argument
/// makes the call a dynamic write (the return value).
fn prototype_passed_to_call(
    source: &str,
    rebound: &NameAnswers<'_>,
    aliases: &[String],
    named: &mut Vec<String>,
) -> bool {
    let mut dynamic = false;
    for (idx, _) in source.match_indices('(') {
        let callee = source[..idx].trim_end();
        let Some(last) = callee.chars().next_back() else {
            continue;
        };
        if !(is_javascript_identifier_char(last) || last == '>') {
            continue;
        }
        if read_only_intrinsic_call(rebound, callee) || intrinsic_method_borrowed(rebound, callee) {
            continue;
        }
        let args = &source[idx + 1..];
        let Some(end) = call_close_offset(args) else {
            dynamic = true;
            continue;
        };
        let args = &args[..end];
        let Some(first) = first_argument(args) else {
            continue;
        };
        if !prototype_shaped(first, aliases) {
            continue;
        }
        match string_literal(next_argument(&args[first.len() + 1..])) {
            Some(member) => named.push(member.to_string()),
            None => dynamic = true,
        }
    }
    dynamic
}

/// Byte offset in `args` (the text after a call's `(`) of the parenthesis
/// that closes the call, when it lies within [`MAX_ARGUMENT_BYTES`]; `None`
/// for a later close or none.
///
/// The search reads only the characters that start within the limit. The
/// rest of the source cannot move a close found there, and a call whose
/// close lies further on is a dynamic write to the caller whatever follows.
/// So a call that wraps a large body is no longer read to its close, and a
/// call that never closes is no longer read to the end of the file; each
/// level of nested wrappers used to read its whole span (#20620).
fn call_close_offset(args: &str) -> Option<usize> {
    // The first character boundary after byte `MAX_ARGUMENT_BYTES`: a
    // character that starts at or before the limit ends within four bytes.
    let window_end = (MAX_ARGUMENT_BYTES + 1..=MAX_ARGUMENT_BYTES + 4)
        .find(|end| args.is_char_boundary(*end))
        .unwrap_or(args.len());
    super::classifier::balanced_close_offset(&args[..window_end])
}

/// Read-only `Object.prototype` methods a test borrows through `.call` or
/// `.apply` (`Object.prototype.hasOwnProperty.call(X.prototype, 'm')`).
const BORROWED_READ_ONLY_METHODS: [&str; 6] = [
    "hasOwnProperty",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toString",
    "toLocaleString",
    "valueOf",
];

/// `true` when `callee` is `<Object|Function|Array>.prototype.<read-only
/// method>.call` (or `.apply`) with an unrebound receiver: it reads its first
/// argument (#18840 review).
fn intrinsic_method_borrowed(rebound: &NameAnswers<'_>, callee: &str) -> bool {
    let path_len: usize = callee
        .chars()
        .rev()
        .take_while(|ch| is_javascript_identifier_char(*ch) || *ch == '.')
        .map(char::len_utf8)
        .sum();
    let path = &callee[callee.len() - path_len..];
    let parts: Vec<&str> = path.split('.').collect();
    let [receiver, "prototype", method, "call" | "apply"] = parts.as_slice() else {
        return false;
    };
    matches!(*receiver, "Object" | "Function" | "Array")
        && BORROWED_READ_ONLY_METHODS.contains(method)
        && !rebound.answer(receiver)
}

/// The contents of `text` when it is one plain string literal (`'m'`, `"m"`
/// or a backtick literal without substitutions or escapes).
fn string_literal(text: &str) -> Option<&str> {
    let text = text.trim();
    let quote = text
        .chars()
        .next()
        .filter(|ch| matches!(ch, '\'' | '"' | '`'))?;
    let inner = text.strip_prefix(quote)?.strip_suffix(quote)?;
    (!inner.is_empty() && !inner.contains([quote, '\\']) && !inner.contains("${")).then_some(inner)
}

/// The top-level argument at the start of `args` (up to the next top-level
/// comma, or the end).
fn next_argument(args: &str) -> &str {
    first_argument(args).unwrap_or(args)
}

/// `true` when `callee` (the text before a call's `(`) is a qualified
/// [`READ_ONLY_CALLEES`] path whose receiver still names the intrinsic: not
/// reached through a member access, and not rebound in `source` (#18322).
fn read_only_intrinsic_call(rebound: &NameAnswers<'_>, callee: &str) -> bool {
    let path_len: usize = callee
        .chars()
        .rev()
        .take_while(|ch| is_javascript_identifier_char(*ch) || *ch == '.')
        .map(char::len_utf8)
        .sum();
    let path = &callee[callee.len() - path_len..];
    if !READ_ONLY_CALLEES.contains(&path) {
        return false;
    }
    let Some((receiver, _)) = path.split_once('.') else {
        return false;
    };
    !rebound.answer(receiver)
}

/// `true` when `source` binds `name` locally, other than `assert` bound to
/// Node's assertion module by `require`. An `import` keeps the intrinsic only
/// for `assert` from one of [`ASSERT_MODULES`]; any other import of the name
/// rebinds it.
fn receiver_rebound(source: &str, name: &str) -> bool {
    for keyword in ["const ", "let ", "var ", "function ", "class "] {
        let key = format!("{keyword}{name}");
        for (idx, _) in source.match_indices(&key) {
            if source[..idx]
                .chars()
                .next_back()
                .is_some_and(|ch| is_javascript_identifier_char(ch) || ch == '.')
            {
                continue;
            }
            let rest = &source[idx + key.len()..];
            if rest
                .chars()
                .next()
                .is_some_and(is_javascript_identifier_char)
            {
                continue;
            }
            if name == "assert" && keyword == "const " && requires_assert_module(rest) {
                continue;
            }
            return true;
        }
    }
    source.match_indices("import ").any(|(idx, _)| {
        let statement = &source[idx..];
        let end = statement.find([';', '\n']).unwrap_or(statement.len());
        let statement = &statement[..end];
        let binds = statement
            .split(|ch: char| !is_javascript_identifier_char(ch))
            .any(|token| token == name);
        binds && !(name == "assert" && from_assert_module(statement))
    })
}

/// `rest` (after `const assert`) is `= require('<assert module>')`.
fn requires_assert_module(rest: &str) -> bool {
    let Some(value) = rest.trim_start().strip_prefix('=') else {
        return false;
    };
    let Some(arg) = value.trim_start().strip_prefix("require(") else {
        return false;
    };
    let arg = arg.trim_start();
    let end = arg.find(')').unwrap_or(arg.len());
    let module = arg[..end].trim().trim_matches(['\'', '"']);
    ASSERT_MODULES.contains(&module)
}

/// An `import` statement whose module specifier is one of [`ASSERT_MODULES`].
fn from_assert_module(statement: &str) -> bool {
    let Some((_, module)) = statement.rsplit_once(" from ") else {
        return false;
    };
    ASSERT_MODULES.contains(&module.trim().trim_matches(['\'', '"']))
}

/// The first top-level argument of `args`, only when a further argument
/// follows.
fn first_argument(args: &str) -> Option<&str> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (offset, ch) in args.char_indices() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' | '`' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => return Some(&args[..offset]),
            _ => {}
        }
    }
    None
}

/// `base[key] = ...` where `base` is prototype-shaped. A string-literal key
/// names the member (pushed to `named`); any other key is a dynamic write
/// (the return value).
fn prototype_index_written(source: &str, aliases: &[String], named: &mut Vec<String>) -> bool {
    let mut dynamic = false;
    for (idx, _) in source.match_indices(']') {
        if !assignment_follows(&source[idx + 1..]) {
            continue;
        }
        let mut depth = 0usize;
        let mut open = None;
        for (at, ch) in source[..=idx].char_indices().rev() {
            match ch {
                ']' => depth += 1,
                '[' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        open = Some(at);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(open) = open else { continue };
        let key = &source[open + 1..idx];
        if key.trim().is_empty() || !prototype_shaped(base_expression(&source[..open]), aliases) {
            continue;
        }
        match string_literal(key) {
            Some(member) => named.push(member.to_string()),
            None => dynamic = true,
        }
    }
    dynamic
}

/// The expression ending `text`: a dotted identifier run, a call chain
/// (`Object.getPrototypeOf(x)`), or a parenthesised group.
fn base_expression(text: &str) -> &str {
    let mut end_depth = 0usize;
    let mut start = text.len();
    for (at, ch) in text.char_indices().rev() {
        match ch {
            ')' | ']' => end_depth += 1,
            '(' | '[' => {
                if end_depth == 0 {
                    break;
                }
                end_depth -= 1;
            }
            _ if end_depth > 0 => {}
            _ if is_javascript_identifier_char(ch) || ch == '.' => {}
            _ => break,
        }
        start = at;
    }
    &text[start..]
}

fn assignment_follows(after: &str) -> bool {
    let after = after.trim_start();
    let compound = [
        "+=", "-=", "*=", "/=", "%=", "**=", "||=", "&&=", "??=", "<<=", ">>=", "&=", "|=", "^=",
    ];
    (after.starts_with('=') && !after.starts_with("==") && !after.starts_with("=>"))
        || compound.iter().any(|op| after.starts_with(op))
}

/// `true` when `source` may replace members on the prototype object of the
/// same-file class `class_name` (#21710). A bare read (`create.prototype =
/// Num.prototype`, `assert.equal(Num.prototype, p)`) does not count.
pub(crate) fn same_file_class_prototype_may_be_mutated(source: &str, class_name: &str) -> bool {
    if !source.contains(class_name) || !source.contains("prototype") {
        return false;
    }
    let aliases = class_prototype_aliases(source, class_name);
    let bound_constructors = constructors_prototype_bound_to_class(source, class_name, &aliases);
    let rebound = NameAnswers::new(source, |_, _| false);
    if class_prototype_self_assigned(source, class_name, &aliases) {
        return true;
    }
    if class_prototype_destructured(source, class_name) {
        return true;
    }
    let mut named = Vec::new();
    if class_prototype_deleted(
        source,
        class_name,
        &aliases,
        &bound_constructors,
        &mut named,
    ) {
        return true;
    }
    let dynamic =
        class_prototype_passed_to_call(
            source,
            class_name,
            &aliases,
            &bound_constructors,
            &rebound,
            &mut named,
        ) || class_prototype_index_written(
            source,
            class_name,
            &aliases,
            &bound_constructors,
            &mut named,
        ) || class_prototype_escapes(source, class_name, &aliases, &bound_constructors, &rebound);
    class_prototype_members_written(
        source,
        class_name,
        &aliases,
        &bound_constructors,
        &mut named,
    );
    dynamic || !named.is_empty()
}

/// Constructors whose `.prototype` property was set from this class's
/// prototype object (`create.prototype = Num.prototype`), so later writes
/// through `create.prototype.member` mutate the class prototype too.
fn constructors_prototype_bound_to_class(
    source: &str,
    class_name: &str,
    aliases: &[String],
) -> Vec<String> {
    let mut names = Vec::new();
    for (idx, _) in source.match_indices(".prototype") {
        let after = &source[idx + ".prototype".len()..];
        if after
            .chars()
            .next()
            .is_some_and(is_javascript_identifier_char)
        {
            continue;
        }
        if !assignment_follows(after) {
            continue;
        }
        let owner = base_expression(&source[..idx]).trim();
        if owner == class_name
            || owner.is_empty()
            || !owner
                .chars()
                .all(|ch| is_javascript_identifier_char(ch) || ch == '$' || ch == '_')
        {
            continue;
        }
        let rhs = assignment_rhs(after);
        if refers_to_class_prototype_object(rhs, class_name, aliases, &names) {
            names.push(owner.to_string());
        }
    }
    names
}

fn assignment_rhs(after: &str) -> &str {
    let after = after.trim_start();
    let start = if after.starts_with('=') && !after.starts_with("==") {
        1
    } else {
        0
    };
    let rest = after[start..].trim_start();
    rest.find([';', '\n']).map_or(rest, |end| &rest[..end])
}

fn refers_to_class_prototype_object(
    expr: &str,
    class_name: &str,
    aliases: &[String],
    bound_constructors: &[String],
) -> bool {
    class_prototype_shaped(expr, class_name, aliases)
        || bound_constructors.iter().any(|name| {
            expr.trim() == format!("{name}.prototype")
                || expr
                    .trim()
                    .strip_prefix('(')
                    .and_then(|inner| inner.strip_suffix(')'))
                    .is_some_and(|inner| inner.trim() == format!("{name}.prototype"))
        })
}

/// Locals that alias only `class_name.prototype` (transitively).
fn class_prototype_aliases(source: &str, class_name: &str) -> Vec<String> {
    let mut aliases: Vec<String> = Vec::new();
    loop {
        let before = aliases.len();
        for keyword in ["const ", "let ", "var "] {
            for (idx, _) in source.match_indices(keyword) {
                if source[..idx]
                    .chars()
                    .next_back()
                    .is_some_and(is_javascript_identifier_char)
                {
                    continue;
                }
                let rest = &source[idx + keyword.len()..];
                let name_len: usize = rest
                    .chars()
                    .take_while(|ch| is_javascript_identifier_char(*ch))
                    .map(char::len_utf8)
                    .sum();
                if name_len == 0 {
                    continue;
                }
                let name = &rest[..name_len];
                let after = rest[name_len..].trim_start();
                let Some(eq) = after.find('=') else { continue };
                if after[..eq].contains([';', '\n', '{'])
                    && !after[..eq].trim_start().starts_with(':')
                {
                    continue;
                }
                let value = &after[eq + 1..];
                if value.starts_with(['=', '>']) {
                    continue;
                }
                let end = value.find([';', '\n']).unwrap_or(value.len());
                if class_prototype_shaped(&value[..end], class_name, &aliases)
                    && !aliases.iter().any(|alias| alias == name)
                {
                    aliases.push(name.to_string());
                }
            }
        }
        late_class_prototype_aliases(source, class_name, &mut aliases);
        if aliases.len() == before {
            return aliases;
        }
    }
}

fn late_class_prototype_aliases(source: &str, class_name: &str, aliases: &mut Vec<String>) {
    for (idx, _) in source.match_indices('=') {
        let value = &source[idx + 1..];
        if value.starts_with(['=', '>']) {
            continue;
        }
        let target = &source[..idx];
        if target
            .chars()
            .next_back()
            .is_some_and(|ch| "=!<>+-*/%&|^?".contains(ch))
        {
            continue;
        }
        let target = target.trim_end();
        let name_len: usize = target
            .chars()
            .rev()
            .take_while(|ch| is_javascript_identifier_char(*ch))
            .map(char::len_utf8)
            .sum();
        let (head, name) = target.split_at(target.len() - name_len);
        if name.is_empty() || head.trim_end().ends_with(['.', ':']) {
            continue;
        }
        let end = value.find([';', '\n']).unwrap_or(value.len());
        if class_prototype_shaped(&value[..end], class_name, aliases)
            && !aliases.iter().any(|alias| alias == name)
        {
            aliases.push(name.to_string());
        }
    }
}

fn class_prototype_shaped(expr: &str, class_name: &str, aliases: &[String]) -> bool {
    let mut text = expr.trim();
    loop {
        let before = text;
        text = text.trim().trim_end_matches('!').trim();
        if let Some(inner) = text.strip_prefix('(')
            && matching_close_offset(inner, ')') == Some(inner.len().saturating_sub(1))
        {
            text = inner[..inner.len() - 1].trim();
            continue;
        }
        if let Some((head, _)) = text.split_once(" as ") {
            text = head.trim();
        }
        if let Some(inner) = text.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
            text = inner.trim();
        }
        if text == before {
            break;
        }
    }
    if text.is_empty() {
        return false;
    }
    if aliases.iter().any(|alias| alias == text) {
        return true;
    }
    bounded_class_prototype(text, class_name)
}

fn bounded_class_prototype(expr: &str, class_name: &str) -> bool {
    expr == format!("{class_name}.prototype")
}

fn class_prototype_self_assigned(source: &str, class_name: &str, aliases: &[String]) -> bool {
    let key = format!("{class_name}.prototype");
    source.match_indices(&key).any(|(idx, _)| {
        if source[..idx]
            .chars()
            .next_back()
            .is_some_and(|ch| is_javascript_identifier_char(ch) || ch == '.')
        {
            return false;
        }
        let rest = &source[idx + key.len()..];
        if rest
            .chars()
            .next()
            .is_some_and(is_javascript_identifier_char)
        {
            return false;
        }
        assignment_follows(rest)
            || rest
                .strip_prefix(".constructor")
                .is_some_and(assignment_follows)
    }) || aliases.iter().any(|alias| {
        let bind = format!("{alias}.constructor");
        source.match_indices(&bind).any(|(idx, _)| {
            !source[..idx]
                .chars()
                .next_back()
                .is_some_and(|ch| is_javascript_identifier_char(ch) || ch == '.')
                && assignment_follows(&source[idx + bind.len()..])
        })
    })
}

fn class_prototype_destructured(source: &str, class_name: &str) -> bool {
    source.match_indices('{').any(|(idx, _)| {
        let Some(end) = source[idx + 1..].find('}') else {
            return false;
        };
        let inner = &source[idx + 1..idx + 1 + end];
        let after = source[idx + 2 + end..].trim_start();
        if !after.starts_with('=')
            || after.starts_with("==")
            || after.starts_with("=>")
            || !inner
                .split(|ch: char| !is_javascript_identifier_char(ch))
                .any(|token| token == "prototype")
        {
            return false;
        }
        let value = after[1..].trim_start();
        let end = value.find([';', '\n']).unwrap_or(value.len());
        let value = value[..end].trim();
        value == class_name
            && value
                .chars()
                .all(|ch| is_javascript_identifier_char(ch) || ch == '$' || ch == '_')
    })
}

fn class_prototype_members_written(
    source: &str,
    class_name: &str,
    aliases: &[String],
    bound_constructors: &[String],
    named: &mut Vec<String>,
) {
    for (idx, _) in source.match_indices('.') {
        let rest = &source[idx + 1..];
        let name_len: usize = rest
            .chars()
            .take_while(|ch| is_javascript_identifier_char(*ch))
            .map(char::len_utf8)
            .sum();
        if name_len == 0 || !assignment_follows(&rest[name_len..]) {
            continue;
        }
        let base = base_expression(&source[..idx]);
        if refers_to_class_prototype_base(base, class_name, aliases, bound_constructors) {
            named.push(rest[..name_len].to_string());
        }
    }
}

fn refers_to_class_prototype_base(
    base: &str,
    class_name: &str,
    aliases: &[String],
    bound_constructors: &[String],
) -> bool {
    if class_prototype_shaped(base, class_name, aliases) {
        return true;
    }
    bound_constructors
        .iter()
        .any(|name| class_prototype_shaped(base, name, &[]))
}

fn class_prototype_index_written(
    source: &str,
    class_name: &str,
    aliases: &[String],
    bound_constructors: &[String],
    named: &mut Vec<String>,
) -> bool {
    let mut dynamic = false;
    for (idx, _) in source.match_indices(']') {
        if !assignment_follows(&source[idx + 1..]) {
            continue;
        }
        let mut depth = 0usize;
        let mut open = None;
        for (at, ch) in source[..=idx].char_indices().rev() {
            match ch {
                ']' => depth += 1,
                '[' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        open = Some(at);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(open) = open else { continue };
        let key = &source[open + 1..idx];
        if key.trim().is_empty()
            || !refers_to_class_prototype_base(
                base_expression(&source[..open]),
                class_name,
                aliases,
                bound_constructors,
            )
        {
            continue;
        }
        match string_literal(key) {
            Some(member) => named.push(member.to_string()),
            None => dynamic = true,
        }
    }
    dynamic
}

fn class_prototype_passed_to_call(
    source: &str,
    class_name: &str,
    aliases: &[String],
    bound_constructors: &[String],
    rebound: &NameAnswers<'_>,
    named: &mut Vec<String>,
) -> bool {
    let mut dynamic = false;
    for (idx, _) in source.match_indices('(') {
        let callee = source[..idx].trim_end();
        let Some(last) = callee.chars().next_back() else {
            continue;
        };
        if !(is_javascript_identifier_char(last) || last == '>') {
            continue;
        }
        if read_only_intrinsic_call(rebound, callee) || intrinsic_method_borrowed(rebound, callee) {
            continue;
        }
        let args = &source[idx + 1..];
        let Some(end) = super::classifier::balanced_close_offset(args) else {
            dynamic = true;
            continue;
        };
        if end > MAX_ARGUMENT_BYTES {
            dynamic = true;
            continue;
        }
        let args = &args[..end];
        let Some(first) = first_argument(args) else {
            continue;
        };
        if !refers_to_class_prototype_object(first, class_name, aliases, bound_constructors) {
            continue;
        }
        let rest = args.get(first.len()..).unwrap_or("").trim_start();
        let rest = rest.strip_prefix(',').unwrap_or(rest).trim_start();
        match string_literal(next_argument(rest)) {
            Some(member) => named.push(member.to_string()),
            None => dynamic = true,
        }
    }
    dynamic
}

fn class_prototype_deleted(
    source: &str,
    class_name: &str,
    aliases: &[String],
    bound_constructors: &[String],
    named: &mut Vec<String>,
) -> bool {
    for (idx, _) in source.match_indices("delete") {
        let before = source[..idx].trim_end();
        if before
            .chars()
            .next_back()
            .is_some_and(|ch| is_javascript_identifier_char(ch) || ch == '.')
        {
            continue;
        }
        let after = source[idx + "delete".len()..].trim_start();
        let end = after.find([';', '\n']).unwrap_or(after.len());
        let expr = after[..end].trim();
        if expr.is_empty() {
            continue;
        }
        if refers_to_class_prototype_object(expr, class_name, aliases, bound_constructors) {
            return true;
        }
        for (dot, _) in expr.match_indices('.') {
            let rest = &expr[dot + 1..];
            let name_len: usize = rest
                .chars()
                .take_while(|ch| is_javascript_identifier_char(*ch))
                .map(char::len_utf8)
                .sum();
            if name_len == 0 {
                continue;
            }
            let base = base_expression(&expr[..dot]);
            if refers_to_class_prototype_base(base, class_name, aliases, bound_constructors) {
                named.push(rest[..name_len].to_string());
                return true;
            }
        }
        for (open, _) in expr.match_indices('[') {
            let Some(close) = expr[open + 1..].find(']') else {
                continue;
            };
            let key = &expr[open + 1..open + 1 + close];
            let base = base_expression(&expr[..open]);
            if refers_to_class_prototype_base(base, class_name, aliases, bound_constructors) {
                if let Some(member) = string_literal(key) {
                    named.push(member.to_string());
                }
                return true;
            }
        }
    }
    false
}

fn class_prototype_escapes(
    source: &str,
    class_name: &str,
    aliases: &[String],
    bound_constructors: &[String],
    rebound: &NameAnswers<'_>,
) -> bool {
    for (idx, open) in source.match_indices(['(', '[']) {
        let before = source[..idx].trim_end();
        let path_len: usize = before
            .chars()
            .rev()
            .take_while(|ch| is_javascript_identifier_char(*ch) || *ch == '.')
            .map(char::len_utf8)
            .sum();
        let path = &before[before.len() - path_len..];
        let after_value = before
            .chars()
            .next_back()
            .is_some_and(|ch| is_javascript_identifier_char(ch) || matches!(ch, ')' | ']' | '>'));
        let skip_first = if open == "[" {
            if after_value && !NON_CALL_KEYWORDS.contains(&path) {
                continue;
            }
            false
        } else {
            if !after_value
                || NON_CALL_KEYWORDS.contains(&path)
                || declares_function(&before[..before.len() - path_len])
                || (NON_WRITING_CALLEES.contains(&path) && !path_receiver_rebound(rebound, path))
                || read_only_intrinsic_call(rebound, before)
                || intrinsic_method_borrowed(rebound, before)
            {
                continue;
            }
            true
        };
        let inner = &source[idx + 1..];
        let close = if open == "[" { ']' } else { ')' };
        let Some(end) = matching_close_offset(inner, close) else {
            continue;
        };
        let items = top_level_items(&inner[..end]);
        let unread = if skip_first && items.len() > 1 {
            &items[1..]
        } else {
            &items[..]
        };
        if unread.iter().any(|item| {
            !item.trim_start().starts_with("typeof ")
                && refers_to_class_prototype_object(item, class_name, aliases, bound_constructors)
        }) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests;
