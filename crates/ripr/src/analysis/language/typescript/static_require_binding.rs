//! #17977: a file-level CommonJS `require` binding in a test file is the
//! same static fact as an `import` statement.
//!
//! The closed-file check behind the untaken-branch and rounding-mode
//! guards refuses any `require(` outside the test bodies, because a loader
//! call can feed the owner an input no name scan sees. That refusal also
//! caught `const test = require('node:test')`, so every CommonJS test file
//! kept the verdict the guard exists to withdraw.
//!
//! One line is exempt, the way one `import` statement is: an unindented
//! `const NAME = require('<literal>')` or
//! `const { a, b: c } = require('<literal>')` whose every local is a
//! binding the import reader recorded from that same module path. The
//! callers then judge the recorded bindings exactly as they judge ES
//! imports (owner module, test framework, or refuse). Any other spelling
//! keeps the refusal: an indented or multi-line binding, `let`/`var`, a
//! computed or template path, a member read off the call, a default in the
//! pattern, a second statement on the line, and a file that rebinds
//! `require` (the import reader records nothing for it).

use super::*;

/// A leading strict directive does not feed an input to the owner (#17972).
/// Check the original file, before removing test bodies or imports could
/// turn a later expression into an apparent directive. Without a semicolon,
/// require a following declaration that cannot continue the string expression.
pub(super) fn after_strict_directive(source: &str) -> &str {
    let Some((first, rest)) = source.trim_start().split_once('\n') else {
        return source;
    };
    let line = first.trim_end();
    let terminated = line.strip_suffix(';');
    if !matches!(
        terminated.unwrap_or(line).trim_end(),
        "'use strict'" | "\"use strict\""
    ) {
        return source;
    }
    let next = rest.trim_start();
    if terminated.is_some() || next.starts_with("const ") || next.starts_with("import ") {
        rest
    } else {
        source
    }
}

/// `true` when `line` is one whole file-level `const` binding of
/// `require('<literal>')` and each name it binds is in `imports` with that
/// module path.
pub(super) fn is_static_require_binding_line(line: &str, imports: &[TypeScriptImport]) -> bool {
    static_require_binding(line).is_some_and(|binding| {
        binding.locals.iter().all(|local| {
            imports.iter().any(|import| {
                import.source == binding.source
                    && import.local == local.local
                    && match local.imported {
                        Some(imported) => {
                            !import.namespace && import.imported.as_deref() == Some(imported)
                        }
                        None => import.namespace,
                    }
            })
        })
    })
}

struct RequireBinding<'a> {
    source: &'a str,
    locals: Vec<RequireLocal<'a>>,
}

/// One bound name: `imported` is the destructured member, `None` for the
/// whole-module binding.
struct RequireLocal<'a> {
    imported: Option<&'a str>,
    local: &'a str,
}

fn static_require_binding(line: &str) -> Option<RequireBinding<'_>> {
    // File level only: an indented binding sits inside a block or callback.
    let rest = line.trim_end().strip_prefix("const ")?;
    let statement = rest.strip_suffix(';').unwrap_or(rest);
    let (pattern, initializer) = statement.split_once('=')?;
    let source = required_literal_path(initializer.trim())?;
    let pattern = pattern.trim();
    let locals = match pattern
        .strip_prefix('{')
        .and_then(|inner| inner.strip_suffix('}'))
    {
        Some(members) => {
            let mut locals = Vec::new();
            for member in members.split(',') {
                let member = member.trim();
                if member.is_empty() {
                    continue;
                }
                let (imported, local) = match member.split_once(':') {
                    Some((imported, local)) => (imported.trim(), local.trim()),
                    None => (member, member),
                };
                if !is_bare_identifier(imported) || !is_bare_identifier(local) {
                    return None;
                }
                locals.push(RequireLocal {
                    imported: Some(imported),
                    local,
                });
            }
            locals
        }
        None if is_bare_identifier(pattern) => vec![RequireLocal {
            imported: None,
            local: pattern,
        }],
        None => return None,
    };
    (!locals.is_empty() && locals.iter().all(|local| local.local != "require"))
        .then_some(RequireBinding { source, locals })
}

/// The path in `require('<path>')` / `require("<path>")` when `text` is
/// exactly that call and the path holds no quote, escape or backtick.
fn required_literal_path(text: &str) -> Option<&str> {
    let argument = text.strip_prefix("require(")?.strip_suffix(')')?.trim();
    let quote = argument
        .chars()
        .next()
        .filter(|ch| matches!(ch, '\'' | '"'))?;
    let path = argument.strip_prefix(quote)?.strip_suffix(quote)?;
    (!path.is_empty() && !path.contains(['\'', '"', '\\', '`'])).then_some(path)
}
