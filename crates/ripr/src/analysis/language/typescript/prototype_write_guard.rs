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
pub(crate) fn prototype_written_dynamically(source: &str) -> bool {
    // `getPrototypeOf` is spelled with a capital P, so `prototype` alone
    // would skip `Object.assign(Object.getPrototypeOf(x), ..)`.
    if !["prototype", "__proto__", "setPrototypeOf", "getPrototypeOf"]
        .iter()
        .any(|word| source.contains(word))
    {
        return false;
    }
    let aliases = prototype_aliases(source);
    setprototypeof_called(source)
        || proto_assigned(source)
        || prototype_destructured(source)
        || prototype_assigned(source, &aliases)
        || prototype_passed_to_call(source, &aliases)
        || prototype_index_written(source, &aliases)
}

/// `true` for an expression that evaluates to a prototype object.
fn prototype_shaped(expr: &str, aliases: &[String]) -> bool {
    let mut text = expr.trim();
    loop {
        let before = text;
        text = text.trim().trim_end_matches('!').trim();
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
        if aliases.len() == before {
            return aliases;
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
/// (`const spy = vi.spyOn; spy(P, 'm')`).
fn prototype_passed_to_call(source: &str, aliases: &[String]) -> bool {
    source.match_indices('(').any(|(idx, _)| {
        let callee = source[..idx].trim_end();
        let Some(last) = callee.chars().next_back() else {
            return false;
        };
        if !(is_javascript_identifier_char(last) || last == '>') {
            return false;
        }
        if read_only_intrinsic_call(source, callee) {
            return false;
        }
        let args = &source[idx + 1..];
        let Some(end) = super::classifier::balanced_close_offset(args) else {
            return true;
        };
        if end > MAX_ARGUMENT_BYTES {
            return true;
        }
        match first_argument(&args[..end]) {
            Some(first) => prototype_shaped(first, aliases),
            None => false,
        }
    })
}

/// `true` when `callee` (the text before a call's `(`) is a qualified
/// [`READ_ONLY_CALLEES`] path whose receiver still names the intrinsic: not
/// reached through a member access, and not rebound in `source` (#18322).
fn read_only_intrinsic_call(source: &str, callee: &str) -> bool {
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
    !receiver_rebound(source, receiver)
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

/// `base[key] = ...` where `base` is prototype-shaped.
fn prototype_index_written(source: &str, aliases: &[String]) -> bool {
    source.match_indices(']').any(|(idx, _)| {
        if !assignment_follows(&source[idx + 1..]) {
            return false;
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
        let Some(open) = open else { return false };
        if source[open + 1..idx].trim().is_empty() {
            return false;
        }
        prototype_shaped(base_expression(&source[..open]), aliases)
    })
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

#[cfg(test)]
mod tests;
