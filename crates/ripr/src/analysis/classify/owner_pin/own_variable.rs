//! #21783: a test that reuses the name of its result (`let v = f(4); ..; let v
//! = f(5); ..`) has one variable per `let`. The readers of a bound result count
//! the uses of a name, so they get the test with every other variable of that
//! name renamed.

use super::{is_plain_identifier, matching_close, whole_word_offsets};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::TestSummary;
use std::ops::Range;

/// `test` for the variable that `name` stands for on line `line`: any other
/// variable of that name has another name of the same length, so an offset
/// means the same in both bodies, and only the assertions beside the variable
/// are left. `None` where the test binds the name once or where the variable
/// is not certain; the caller then reads the whole test.
pub(super) fn own_variable(test: &TestSummary, name: &str, line: usize) -> Option<TestSummary> {
    let body: &str = &test.body;
    if !is_plain_identifier(name) || body.matches("let ").count() < 2 {
        return None;
    }
    let masked = mask_comments_and_strings(body);
    let lets = lets_of(&masked, name);
    if lets.len() < 2 || !(test.start_line..=test.end_line).contains(&line) {
        return None;
    }
    let read_at = match line - test.start_line {
        0 => 0,
        breaks => masked.match_indices('\n').nth(breaks - 1)?.0 + 1,
    };
    let read_line = read_at..read_at + masked[read_at..].find('\n').unwrap_or(masked.len());
    // An assertion carries its line only, so one beside a `let` of the name
    // could read either variable.
    if lets.iter().any(|at| read_line.contains(at)) {
        return None;
    }
    let earlier = lets.iter().rev().filter(|at| **at < read_at);
    let (before, block_end) = earlier
        .map(|at| (*at, leaves_block_at(&masked, *at)))
        .find(|(_, end)| end.is_none_or(|end| read_at < end))?;
    let own = span(&masked, name, before..block_end?, &lets)?;
    // `let v = v * 2;` reads the variable before it.
    let statement = &masked[before..statement_end(&masked, before)?];
    if whole_word_offsets(statement, name).len() != 1 {
        return None;
    }
    let other = unused_name(body, name)?;
    let mut renamed = body.to_string();
    for at in whole_word_offsets(&masked, name) {
        if !own.contains(&at) {
            renamed.replace_range(at..at + name.len(), &other);
        }
    }
    let line_of = |at: usize| test.start_line + masked[..at].matches('\n').count();
    let own_lines = line_of(own.start)..=line_of(own.end.saturating_sub(1));
    let assertions = test.assertions.iter();
    let beside = assertions.filter(|fact| own_lines.contains(&fact.line));
    Some(TestSummary {
        name: test.name.clone(),
        file: test.file.clone(),
        start_line: test.start_line,
        end_line: test.end_line,
        body: renamed.into(),
        calls: test.calls.clone(),
        assertions: beside.cloned().collect(),
        literals: test.literals.clone(),
        attrs: test.attrs.clone(),
        nested_fn_names: test.nested_fn_names.clone(),
        let_bindings: test.let_bindings.clone(),
        generated: test.generated,
    })
}

/// `text`, a part of the renamed test's body, in the body of `test`.
pub(super) fn in_whole_test<'a>(
    test: &'a TestSummary,
    own: &TestSummary,
    text: &str,
) -> Option<&'a str> {
    let start = (text.as_ptr() as usize).checked_sub(own.body.as_ptr() as usize)?;
    test.body.get(start..start.checked_add(text.len())?)
}

/// Where the `let` statements that bind `name` start. The condition of an `if
/// let` or a `while let` is none: its variable ends with its block.
fn lets_of(masked: &str, name: &str) -> Vec<usize> {
    let mut lets = whole_word_offsets(masked, "let");
    lets.retain(|at| {
        let before = masked[..*at].trim_end();
        let condition = ["if", "while", "&&", "||", "("];
        let rest = &masked[*at..];
        let pattern = &rest[..rest.find('=').unwrap_or(rest.len())];
        !condition.iter().any(|word| before.ends_with(word))
            && !whole_word_offsets(pattern, name).is_empty()
    });
    lets
}

/// Where the block around `at` closes.
fn leaves_block_at(masked: &str, at: usize) -> Option<usize> {
    let mut depth = 0_i64;
    masked.bytes().enumerate().skip(at).find_map(|(at, byte)| {
        depth += i64::from(byte == b'{') - i64::from(byte == b'}');
        (depth < 0).then_some(at)
    })
}

/// The part of `block`, which starts at a `let`, where the variable of that
/// `let` can be named: up to the next `let` of its name in the same block,
/// whose value may still read it, or to the end of the block.
fn span(masked: &str, name: &str, block: Range<usize>, lets: &[usize]) -> Option<Range<usize>> {
    let (start, block_end) = (block.start, block.end);
    let mut later = lets.iter().filter(|at| **at > start);
    let next = later.find(|at| {
        let between = masked.get(start..**at).unwrap_or("}");
        let opened = between.matches('{').count();
        **at < block_end && !between.is_empty() && opened == between.matches('}').count()
    });
    let Some(next) = next else {
        return Some(start..block_end);
    };
    let end = statement_end(masked, *next)?;
    let statement = &masked[*next..end];
    let value = &statement[statement.find('=')?..];
    let read_again = !whole_word_offsets(value, name).is_empty();
    Some(start..if read_again { end } else { *next })
}

/// Where the statement at `at` ends, before its `;`.
fn statement_end(masked: &str, at: usize) -> Option<usize> {
    let bytes = masked.as_bytes();
    let mut at = at;
    loop {
        let close = match bytes.get(at)? {
            b';' => return Some(at),
            b'(' => b')',
            b'[' => b']',
            b'{' => b'}',
            b')' | b']' | b'}' => return None,
            _ => {
                at += 1;
                continue;
            }
        };
        at = matching_close(masked, at, bytes[at], close)? + 1;
    }
}

/// A name as long as `name` that `body` does not contain.
fn unused_name(body: &str, name: &str) -> Option<String> {
    let mut letters = (b'a'..=b'z').chain(b'A'..=b'Z').map(char::from);
    letters.find_map(|letter| {
        let other = format!("{letter}{}", name.get(1..)?);
        let keyword = matches!(
            other.as_str(),
            "as" | "do"
                | "fn"
                | "if"
                | "in"
                | "dyn"
                | "for"
                | "gen"
                | "let"
                | "mod"
                | "mut"
                | "pub"
                | "ref"
                | "try"
                | "use"
                | "else"
                | "enum"
                | "impl"
                | "loop"
                | "move"
                | "self"
                | "true"
                | "type"
        );
        (!keyword && whole_word_offsets(body, &other).is_empty()).then_some(other)
    })
}
