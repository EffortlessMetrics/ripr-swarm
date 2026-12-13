//! RIPR-SPEC-0248 rule 5: a symbol-keyed property of a returned object is
//! invisible to an assertion that clones the result first.
//!
//! `return { host, [protocolRelative]: !protocol }` carries a property keyed
//! by a module `Symbol`. `structuredClone(parseURL(input))` copies string keys
//! only, so `expect(structuredClone(parseURL(input))).toEqual(out)` passes on
//! the edited `[protocolRelative]: protocol` just as it does on the original.
//! These readers bound the changed line, the owner's returned object and the
//! module declaration so the rule never fires on a shape it cannot read.

use super::*;

/// The identifier of a one-line computed property `[ident]: <value>,` whose
/// value is a plain expression ended by a comma, or `None` for any other
/// shape: a literal or expression key, a method, a shorthand, a second
/// property on the line, a value that continues on the next line, a last
/// property without a trailing comma, or a value that can run code of its
/// own (see [`value_is_plain`]).
pub(crate) fn ts_symbol_key_property(line_text: &str) -> Option<String> {
    let masked = ts_mask_literals_and_comments(line_text.trim());
    let rest = masked.strip_prefix('[')?;
    let close = rest.find(']')?;
    let key = rest[..close].trim();
    if !is_plain_identifier(key) {
        return None;
    }
    let value = rest[close + 1..]
        .trim_start()
        .strip_prefix(':')?
        .trim()
        .strip_suffix(',')?
        .trim();
    value_is_plain(value).then(|| key.to_string())
}

/// `true` when the masked `value` only reads names and literals through
/// operators that never call, write, coerce or throw: `!`, `===`, `!==`,
/// `&&`, `||`, `typeof`, `void` and `? :`. No call, index, member access,
/// object, array, template, spread, comma, assignment, update or arrow, none
/// of the words that run or test an object (`await`, `yield`, `new`,
/// `delete`, `in`, `instanceof`), and no arithmetic, bitwise, relational or
/// loose-equality operator: `+input` throws on a `bigint`, and `a < b` or
/// `a == b` runs an operand's `valueOf`. Evaluating such a value has no
/// effect a test could see other than the value itself, so a property
/// nothing reads stays unseen. A second property on the line
/// (`[tag]: a, host: b,`) carries a comma or a colon outside `? :` and is
/// refused with the rest.
fn value_is_plain(value: &str) -> bool {
    if value.is_empty() {
        return false;
    }
    // The only operators that keep an `=`, `&` or `|` are the four below.
    let value = value
        .replace("!==", " ")
        .replace("===", " ")
        .replace("&&", " ")
        .replace("||", " ");
    let chars: Vec<char> = value.chars().collect();
    let mut ternaries = 0usize;
    for (at, ch) in chars.iter().enumerate() {
        let previous = at.checked_sub(1).and_then(|i| chars.get(i)).copied();
        let next = chars.get(at + 1).copied();
        let allowed = match ch {
            '(' | ')' | '[' | ']' | '{' | '}' | '`' | ',' | ';' | '\\' | '#' | '@' => false,
            '=' | '&' | '|' | '+' | '-' | '*' | '/' | '%' | '<' | '>' | '~' | '^' => false,
            '.' => {
                previous.is_some_and(|c| c.is_ascii_digit())
                    && next.is_some_and(|c| c.is_ascii_digit())
            }
            '?' => {
                ternaries += 1;
                !matches!(next, Some('.' | '?')) && previous != Some('?')
            }
            ':' => match ternaries.checked_sub(1) {
                Some(open) => {
                    ternaries = open;
                    true
                }
                None => false,
            },
            _ => true,
        };
        if !allowed {
            return false;
        }
    }
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let runs_code = value.split(|c: char| !is_word(c)).any(|word| {
        matches!(
            word,
            "await" | "yield" | "new" | "delete" | "in" | "instanceof"
        )
    });
    ternaries == 0 && !runs_code
}

/// `true` when the test file's source can give `structuredClone` another
/// meaning: the name appears anywhere other than as the callee of a plain
/// call (a declaration, an assignment, a parameter, a member such as
/// `globalThis.structuredClone` or `utils.structuredClone`), or inside a
/// string or comment (`vi.stubGlobal("structuredClone", ...)`). Fail closed:
/// a harmless mention in a comment also answers `true`.
pub(crate) fn ts_file_may_rebind_structured_clone(test_file_source: &str) -> bool {
    const NAME: &str = "structuredClone";
    let masked = ts_mask_literals_and_comments(test_file_source);
    let calls = word_positions(&masked, NAME);
    if calls.len() != test_file_source.matches(NAME).count() {
        return true;
    }
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    calls.iter().any(|at| {
        let before = masked[..*at].trim_end();
        let previous_word = before.rsplit(|c: char| !is_word(c)).next().unwrap_or("");
        !masked[at + NAME.len()..].trim_start().starts_with('(')
            || before.ends_with('.')
            || matches!(previous_word, "function" | "class" | "new")
    })
}

/// `true` when every statement at the top level of the module is a
/// declaration that runs no code of its own when the module loads: a named
/// import, a `function`, an `interface`, a one-line `type` alias, or a `const`
/// whose initializer is a string, number, `true`, `false`, `null`, regular
/// expression, `Symbol(...)` or `Symbol.for(...)`. Any other statement (an
/// assignment, a call, a loop, a `class`, an `enum`, a `const` with a computed
/// initializer, a namespace or side-effect import, a re-export) answers
/// `false`: module-level code can patch `Symbol.for`, the copy function or
/// the module's own exports before any test runs, in ways no word list names.
pub(crate) fn ts_module_only_declares(module_source: &str) -> bool {
    let masked = ts_mask_literals_and_comments(module_source);
    // The module's top-level text: everything inside a bracket pair is
    // dropped, the brackets themselves stay.
    let mut top = String::new();
    let mut depth = 0usize;
    for ch in masked.chars() {
        match ch {
            '(' | '[' | '{' => {
                if depth == 0 {
                    top.push(ch);
                }
                depth += 1;
            }
            ')' | ']' | '}' => {
                let Some(outer) = depth.checked_sub(1) else {
                    return false;
                };
                depth = outer;
                if depth == 0 {
                    top.push(ch);
                }
            }
            _ if depth == 0 => top.push(ch),
            _ => {}
        }
    }
    depth == 0
        && top
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .all(is_inert_declaration)
}

/// One top-level line, brackets emptied, that is an allowed declaration.
fn is_inert_declaration(line: &str) -> bool {
    let line = line.strip_suffix(';').unwrap_or(line);
    if line.contains([';', '`']) {
        return false;
    }
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let mut tokens = line.split_whitespace().peekable();
    let exported = tokens.next_if_eq(&"export").is_some();
    let is_async = tokens.next_if_eq(&"async").is_some();
    let Some(keyword) = tokens.next() else {
        return false;
    };
    if is_async && keyword != "function" {
        return false;
    }
    let rest: String = tokens.collect();
    let after_name = |text: &str| -> Option<String> {
        let name_len = text.find(|c: char| !is_word(c)).unwrap_or(text.len());
        let starts_with_digit = text.starts_with(|c: char| c.is_ascii_digit());
        (name_len > 0 && !starts_with_digit).then(|| text[name_len..].to_string())
    };
    match keyword {
        "import" if !exported => {
            let clause = rest.strip_prefix("type").unwrap_or(&rest);
            matches!(clause, "{}from\"\"" | "{}from''")
        }
        "function" => after_name(&rest).is_some_and(|tail| {
            tail.strip_prefix("()").is_some_and(|tail| {
                tail == "{}"
                    || tail
                        .strip_prefix(':')
                        .and_then(|tail| tail.strip_suffix("{}"))
                        .is_some_and(|ty| {
                            !ty.is_empty()
                                && ty.chars().all(|c| {
                                    is_word(c)
                                        || matches!(
                                            c,
                                            '|' | '&'
                                                | '<'
                                                | '>'
                                                | ','
                                                | '.'
                                                | '?'
                                                | '"'
                                                | '\''
                                                | '['
                                                | ']'
                                        )
                                })
                        })
            })
        }),
        "interface" => after_name(&rest)
            .is_some_and(|tail| tail.ends_with("{}") && !tail.contains(['=', '(', ')'])),
        "type" => after_name(&rest).is_some_and(|tail| tail.starts_with(['=', '<'])),
        "const" => after_name(&rest).is_some_and(|tail| {
            tail.strip_prefix('=').is_some_and(|init| {
                let number = !init.is_empty()
                    && init.starts_with(|c: char| c.is_ascii_digit())
                    && init
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_');
                // The mask keeps a regular expression's slashes when it reads the
                // text lexically and blanks the closing one when the parser
                // located the literal.
                let regex = init == "/"
                    || init
                        .strip_prefix("//")
                        .is_some_and(|flags| flags.chars().all(|c| c.is_ascii_lowercase()));
                number
                    || regex
                    || matches!(
                        init,
                        "\"\"" | "''" | "true" | "false" | "null" | "Symbol()" | "Symbol.for()"
                    )
            })
        }),
        _ => false,
    }
}

/// `true` when the module declares `ident` exactly once, at column zero, as
/// `const ident = Symbol(...)` or `Symbol.for(...)` (optionally exported), the
/// call being the whole initializer (`Symbol.for("a").toString()` is a string
/// key), and never imports, redeclares or rebinds it, nor mentions `Symbol`
/// anywhere else (a declaration, an import on any line, an assignment). A
/// module that names `structuredClone`, `globalThis`, `global`, `self` or
/// `window`, or holds a backslash, outside strings and comments refuses as
/// well, and so does one that spells `structuredClone` or `stubGlobal`
/// anywhere, a string included (`vi.stubGlobal("structuredClone", ...)`).
pub(crate) fn ts_module_symbol_const(module_source: &str, ident: &str) -> bool {
    if !ts_module_only_declares(module_source) {
        return false;
    }
    let masked = ts_mask_literals_and_comments(module_source);
    // The owner's module can install its own copy function or patch a global
    // through the global object; any of these words refuses, and so does a
    // backslash outside strings and comments, which can spell one of them as
    // an identifier escape (`global\u0054his`).
    if ["structuredClone", "globalThis", "global", "self", "window"]
        .iter()
        .any(|word| !word_positions(&masked, word).is_empty())
        || masked.contains('\\')
        || module_source.contains("structuredClone")
        || module_source.contains("stubGlobal")
    {
        return false;
    }
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let binds_name = |name: &str| {
        let mut declarations = 0usize;
        for (at, _) in masked.match_indices(name) {
            let before = &masked[..at];
            let after = &masked[at + name.len()..];
            if before.chars().next_back().is_some_and(is_word)
                || after.chars().next().is_some_and(is_word)
            {
                continue;
            }
            let keyword = before
                .trim_end()
                .rsplit(|c: char| !is_word(c))
                .next()
                .unwrap_or("");
            if matches!(
                keyword,
                "const" | "let" | "var" | "function" | "class" | "type" | "interface" | "enum"
            ) {
                declarations += 1;
            }
        }
        declarations
    };
    // `Symbol` may appear once, as the callee of the declaration checked
    // below: any other mention (a multi-line import, a destructured
    // `require`, `globalThis.Symbol = ...`) could give it another meaning.
    if binds_name("Symbol") != 0
        || binds_name(ident) != 1
        || word_positions(&masked, "Symbol").len() != 1
    {
        return false;
    }
    // An import line naming the identifier can bind it too.
    let imported = masked.lines().any(|line| {
        let line = line.trim_start();
        (line.starts_with("import") || line.starts_with("export {") || line.starts_with("export *"))
            && (!word_positions(line, ident).is_empty()
                || !word_positions(line, "Symbol").is_empty())
    });
    if imported {
        return false;
    }
    masked.lines().any(|line| {
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some(rest) = line.strip_prefix("const ") else {
            return false;
        };
        let Some((name, initializer)) = rest.split_once('=') else {
            return false;
        };
        let initializer = initializer.trim().trim_end_matches(';').trim_end();
        name.trim() == ident
            && initializer
                .strip_prefix("Symbol.for")
                .or_else(|| initializer.strip_prefix("Symbol"))
                .is_some_and(is_one_call_argument_list)
    })
}

/// `true` when, in the owner's source, `lines[changed]` is a property of an
/// object literal that the owner's own function body returns directly
/// (`return {` at the function's top level), and every mention of `ident` in
/// the owner is a computed property key `[ident]:` at a property start. A
/// read (`x[ident]`), a parameter, a local binding or an alias refuses, and
/// so does any mention before the returned literal opens (an array-pattern
/// parameter `[ident]: T[]` has the same spelling as a computed key).
/// The literal's closing brace must end the return statement and be followed
/// only by the owner's closing brace, so the owner cannot return a member of
/// the literal (`}[alias]`).
///
/// The owner must also hold no `this` word and no `get` or `set` word outside
/// a member access (`map.get(k)` is a call, `get enabled() { ... }` is an
/// accessor). `structuredClone` evaluates an enumerable string-keyed getter
/// and copies its value, so a getter that reads the symbol-keyed property
/// through `this` (by an alias of the key declared outside the owner, or by
/// listing the object's symbol keys) lets a clone-only assertion see the edit.
pub(crate) fn ts_owner_returns_symbol_key(lines: &[String], changed: usize, ident: &str) -> bool {
    let masked = ts_mask_literals_and_comments(&lines.join("\n"));
    let masked_lines: Vec<&str> = masked.split('\n').collect();
    if masked_lines.len() != lines.len() || changed == 0 || changed >= lines.len() {
        return false;
    }
    if !word_positions(&masked, "this").is_empty() {
        return false;
    }
    for accessor in ["get", "set"] {
        for at in word_positions(&masked, accessor) {
            if !masked[..at].trim_end().ends_with('.') {
                return false;
            }
        }
    }
    for at in word_positions(&masked, ident) {
        let before = masked[..at].trim_end();
        let after = masked[at + ident.len()..].trim_start();
        let key_start = before
            .strip_suffix('[')
            .map(str::trim_end)
            .is_some_and(|rest| rest.is_empty() || rest.ends_with(['{', ',']));
        let key_end = after
            .strip_prefix(']')
            .is_some_and(|rest| rest.trim_start().starts_with(':'));
        if !(key_start && key_end) {
            return false;
        }
    }
    // Unmatched openers before the changed line, outermost last.
    let prefix = masked_lines[..changed].join("\n");
    let mut depth = 0usize;
    let mut openers: Vec<(char, usize)> = Vec::new();
    for (at, ch) in prefix.char_indices().rev() {
        match ch {
            ')' | ']' | '}' => depth += 1,
            '(' | '[' | '{' if depth > 0 => depth -= 1,
            '(' | '[' | '{' => openers.push((ch, at)),
            _ => {}
        }
    }
    let [(first, first_at), (second, second_at)] = openers.as_slice() else {
        return false;
    };
    let head = prefix[..*first_at].trim_end();
    let returns = head.strip_suffix("return").is_some_and(|rest| {
        !rest
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '$')
    });
    // Every mention of the key sits inside the returned literal: a mention
    // before its opener (`, [tag]: string[]` in the parameter list is an
    // array pattern that shadows the module's symbol) refuses.
    let inside_literal = word_positions(&masked, ident)
        .into_iter()
        .all(|at| at > *first_at);
    // Nothing follows the literal but the end of the return statement and
    // the owner's closing brace: `}[alias]` or `}.host` returns something
    // other than the object.
    let mut depth = 0usize;
    let mut close = None;
    for (at, ch) in masked[*first_at..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    close = Some(*first_at + at);
                    break;
                }
            }
            _ => {}
        }
    }
    let ends_owner = close.is_some_and(|close| {
        let rest: String = masked[close + 1..]
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        rest == "}" || rest == ";}"
    });
    *first == '{'
        && *second == '{'
        && returns
        && inside_literal
        && ends_owner
        && *second_at < masked_lines[0].len()
}

/// `true` when the owner's module can make the exported name stand for
/// something other than the owner: `owner` is named anywhere outside strings
/// and comments other than directly before a `(` (its declaration as a
/// function, or a call) or directly after `const`. An alias (`const orig =
/// parse`), an assignment or a destructuring target (`[parse] = [wrapper]`)
/// and a re-export answer `true`; so does a module that never names it, one
/// that spells the owner's name as a whole quoted string, and one that names
/// `exports`, `module`, `require`, `Reflect` or `defineProperty`, since each
/// can replace the export through the module's export object.
pub(crate) fn ts_module_may_rebind_owner(module_source: &str, owner: &str) -> bool {
    let masked = ts_mask_literals_and_comments(module_source);
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let mentions = word_positions(&masked, owner);
    // The module's export object reached by name (`exports["parse"] = ...`
    // under a CommonJS transform, `Reflect.get(me, "parse")`,
    // `Object.defineProperty(exports, "parse", ...)`).
    let by_name = ['"', '\'', '`']
        .iter()
        .any(|quote| module_source.contains(&format!("{quote}{owner}{quote}")))
        || ["exports", "module", "require", "Reflect", "defineProperty"]
            .iter()
            .any(|word| !word_positions(&masked, word).is_empty());
    by_name
        || mentions.is_empty()
        || mentions.into_iter().any(|at| {
            let called = masked[at + owner.len()..].trim_start().starts_with('(');
            let declared_const =
                masked[..at].trim_end().rsplit(|c: char| !is_word(c)).next() == Some("const");
            !(called || declared_const)
        })
}

/// `true` when every name the property value on `line_text` reads is bound
/// in the owner before the changed line by a `const`, `let` or `var` statement
/// that starts at the top level of the owner's body on an earlier line: one
/// name directly before the `=`, or a destructuring pattern that names it
/// before the first `=`. A parameter is not read (a header can spell the same
/// name in a type). Reading any other name can throw (an undeclared name, a binding still
/// in its temporal dead zone, a global with a throwing getter), and a throw
/// while the object is built is seen by every assertion on the owner. The
/// words `typeof`, `void`, `true`, `false`, `null` and `undefined` and number
/// literals are not names.
pub(crate) fn ts_value_names_are_owner_bindings(
    lines: &[String],
    changed: usize,
    line_text: &str,
) -> bool {
    let masked_line = ts_mask_literals_and_comments(line_text.trim());
    let Some(value) = masked_line
        .split_once(']')
        .and_then(|(_, rest)| rest.trim_start().strip_prefix(':'))
    else {
        return false;
    };
    let masked = ts_mask_literals_and_comments(&lines.join("\n"));
    let masked_lines: Vec<&str> = masked.split('\n').collect();
    if masked_lines.len() != lines.len() || changed >= lines.len() {
        return false;
    }
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    value
        .split(|c: char| !is_word(c))
        .filter(|word| !word.is_empty())
        .all(|word| {
            matches!(
                word,
                "typeof" | "void" | "true" | "false" | "null" | "undefined"
            ) || word.starts_with(|c: char| c.is_ascii_digit())
                || (1..changed).any(|at| declares_at_body_top(&masked_lines, at, word))
        })
}

/// `true` when masked line `at` starts a `const`, `let` or `var` statement at
/// the top level of the owner's body (exactly one unmatched opener, a brace,
/// precedes it) and binds `name` before its first `=`: either `name` alone,
/// or a destructuring pattern that opens directly after the keyword and holds
/// nothing but names, commas and brackets.
fn declares_at_body_top(masked_lines: &[&str], at: usize, name: &str) -> bool {
    let line = masked_lines[at].trim_start();
    if !["const ", "let ", "var "]
        .iter()
        .any(|keyword| line.starts_with(keyword))
    {
        return false;
    }
    // The declarators before the first `=`: names, commas and destructuring
    // brackets only. A line with no `=`, or with a second statement, a call,
    // a block or an annotation before it (`let q; if (x) { let name; }`),
    // does not bind `name` at the top level.
    let Some((head, _)) = line.split_once('=') else {
        return false;
    };
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let declarators = head
        .split_once(char::is_whitespace)
        .map_or("", |(_, rest)| rest.trim());
    let bound = if declarators.starts_with(['[', '{']) {
        declarators
            .chars()
            .all(|c| is_word(c) || c.is_whitespace() || matches!(c, ',' | '[' | ']' | '{' | '}'))
            && !word_positions(declarators, name).is_empty()
    } else {
        // One plain name: `const enum E { A, name ` is not a declarator.
        declarators == name
    };
    if !bound {
        return false;
    }
    let prefix = masked_lines[..at].join("\n");
    let mut depth = 0usize;
    let mut openers: Vec<char> = Vec::new();
    for ch in prefix.chars().rev() {
        match ch {
            ')' | ']' | '}' => depth += 1,
            '(' | '[' | '{' if depth > 0 => depth -= 1,
            '(' | '[' | '{' => openers.push(ch),
            _ => {}
        }
    }
    openers == ['{']
}

/// `true` when the test file's source can read the symbol-keyed property
/// outside the assertions the rule accounts for: it names `key` anywhere (a
/// setup hook or file-level code reading `result[key]`), or lists an object's
/// symbol keys (`Object.getOwnPropertySymbols`, `Reflect.ownKeys`). The name
/// inside a string or comment also answers `true`.
pub(crate) fn ts_file_may_read_symbol_key(test_file_source: &str, key: &str) -> bool {
    !word_positions(test_file_source, key).is_empty()
        || ["getOwnPropertySymbols", "ownKeys"]
            .iter()
            .any(|reader| test_file_source.contains(reader))
}

/// `true` when the test file's source registers a setup or teardown hook
/// (`beforeEach`, `afterEach`, `beforeAll`, `afterAll`) or names a snapshot
/// matcher. A hook can assert on the owner outside every test body, and a
/// snapshot prints symbol keys, so either can see the property without
/// naming the key.
pub(crate) fn ts_file_may_assert_outside_tests(test_file_source: &str) -> bool {
    let masked = ts_mask_literals_and_comments(test_file_source);
    ["beforeEach", "afterEach", "beforeAll", "afterAll"]
        .iter()
        .any(|hook| !word_positions(&masked, hook).is_empty())
        || masked.contains("Snapshot")
}

/// The number of assertion entry words in a test body: each `expect` word
/// and each word that starts with `assert`, outside strings and comments.
/// The rule compares it with the assertions it accounted for, so an
/// assertion the extractor did not record (inside a nested callback) is
/// still counted.
pub(crate) fn ts_assertion_entry_words(test_body: &str) -> usize {
    let masked = ts_mask_literals_and_comments(test_body);
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    masked
        .split(|c: char| !is_word(c))
        .filter(|word| *word == "expect" || word.starts_with("assert"))
        .count()
}

/// Word-bounded mentions of any of `names` in the test file, outside strings
/// and comments and outside one-line static imports (`import ... from ...`).
/// A dynamic `import(...)`, a `require(...)` and a continuation line of a
/// multi-line import are counted, so they refuse rather than hide a mention.
pub(crate) fn ts_file_owner_mentions(test_file_source: &str, names: &[&str]) -> usize {
    let masked = ts_mask_literals_and_comments(test_file_source);
    masked
        .lines()
        .filter(|line| !is_one_line_static_import(line))
        .map(|line| {
            names
                .iter()
                .map(|name| word_positions(line, name).len())
                .sum::<usize>()
        })
        .sum()
}

/// `true` when the masked `line` is exactly one static import and nothing
/// else: `import <clause> from "<module>"` with an optional semicolon. Code
/// after the import on the same line (`...; const p = parse;`) is not.
fn is_one_line_static_import(line: &str) -> bool {
    let line = line.trim();
    let line = line.strip_suffix(';').unwrap_or(line).trim_end();
    line.starts_with("import ")
        && line.contains(" from ")
        && line.ends_with(['"', '\''])
        && !line.contains(['(', ';'])
}

/// `true` when the test file's source can reach a module's exports without
/// naming them in a static named import: any `import` that does not open a
/// named clause (a namespace or default import, a dynamic `import(...)`,
/// `import.meta`, a side-effect import), a `default` member, `* as`,
/// `require`, `importActual`/`requireActual` or `Reflect`. Each can call the owner
/// under a spelling the mention count cannot see (`m["parse"]`, a re-exported
/// default), so the rule steps aside.
pub(crate) fn ts_file_may_reach_exports_indirectly(test_file_source: &str) -> bool {
    let masked = ts_mask_literals_and_comments(test_file_source);
    // Every `import` word must open a named clause: `import {` or
    // `import type {`, whatever whitespace separates them. A default
    // import, `import *`, `import(`, `import.meta` and a side-effect import
    // all answer `true`.
    let other_import = word_positions(&masked, "import").iter().any(|at| {
        let rest = masked[at + "import".len()..].trim_start();
        let rest = rest
            .strip_prefix("type")
            .filter(|after| after.starts_with(char::is_whitespace))
            .map(str::trim_start)
            .unwrap_or(rest);
        !rest.starts_with('{')
    });
    other_import
        || masked.contains("* as")
        || [
            "require",
            "importActual",
            "requireActual",
            "Reflect",
            "default",
        ]
        .iter()
        .any(|word| !word_positions(&masked, word).is_empty())
}

/// The argument of a whole `structuredClone(<argument>)` expression.
pub(crate) fn ts_structured_clone_argument(observed: &str) -> Option<&str> {
    let inner = observed
        .trim()
        .strip_prefix("structuredClone")?
        .trim_start()
        .strip_prefix('(')?
        .strip_suffix(')')?;
    paren_balanced(inner).then(|| inner.trim())
}

/// `true` when `text` is exactly one parenthesised argument list: it opens
/// with `(` and that parenthesis closes at the last character.
fn is_one_call_argument_list(text: &str) -> bool {
    if !text.starts_with('(') {
        return false;
    }
    let mut depth = 0usize;
    for (at, ch) in text.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => match depth.checked_sub(1) {
                Some(0) => return at + ch.len_utf8() == text.len(),
                Some(next) => depth = next,
                None => return false,
            },
            _ => {}
        }
    }
    false
}

fn paren_balanced(text: &str) -> bool {
    let mut depth = 0usize;
    for ch in text.chars() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => match depth.checked_sub(1) {
                Some(next) => depth = next,
                None => return false,
            },
            _ => {}
        }
    }
    depth == 0
}

/// Byte offsets of word-bounded occurrences of `name` in `text`.
fn word_positions(text: &str, name: &str) -> Vec<usize> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    text.match_indices(name)
        .filter(|(at, _)| {
            !text[..*at].chars().next_back().is_some_and(is_word)
                && !text[at + name.len()..].chars().next().is_some_and(is_word)
        })
        .map(|(at, _)| at)
        .collect()
}
