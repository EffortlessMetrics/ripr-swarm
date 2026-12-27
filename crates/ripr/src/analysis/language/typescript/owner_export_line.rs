//! #17977: a file-level statement that only exports the owner under its own
//! name is not a second use of the owner.
//!
//! The untaken-branch guard, the boundary-input miss and the literal-arm
//! witness all need the owner module to name the owner once, at its
//! declaration: a second mention may be a recursive call, a self alias or a
//! renamed export that re-enters the owner with an input no test shows.
//! That count also caught the statement a CommonJS module must end with
//! (`module.exports = { price }`), so those readers never applied to a
//! CommonJS owner, and it caught `export { price }` and
//! `export default price` in an ES module.
//!
//! One line is exempt, the way the `export` keyword on a declaration is: an
//! unindented statement that is exactly one of
//!
//! - `module.exports = { a, price, b }` (shorthand members only),
//! - `module.exports = price`,
//! - `exports.price = price` / `module.exports.price = price`,
//! - `export { a, price, b }` (no `as`, no `from`),
//! - `export default price`.
//!
//! Anything else keeps the count: a renamed member (`{ cost: price }`,
//! `price as cost`), a wrapped value (`memo(price)`), an indented or
//! multi-line statement, a trailing comment or a second statement.

use super::*;

/// How many word-bounded mentions of `name` sit on lines of `source` that
/// are wholly a plain export of `name` under its own name.
pub(super) fn owner_export_line_mentions(source: &str, name: &str) -> usize {
    source
        .lines()
        .map(|line| export_line_mentions(line, name))
        .sum()
}

fn export_line_mentions(line: &str, name: &str) -> usize {
    // File level only: an indented statement sits inside a block.
    let statement = line.trim_end();
    let statement = statement.strip_suffix(';').unwrap_or(statement);
    if let Some(members) = statement
        .strip_prefix("export {")
        .or_else(|| strip_assignment(statement, "module.exports")?.strip_prefix('{'))
        .and_then(|rest| rest.strip_suffix('}'))
    {
        return shorthand_member_mentions(members, name);
    }
    if statement.strip_prefix("export default ") == Some(name)
        || strip_assignment(statement, "module.exports") == Some(name)
    {
        return 1;
    }
    let named_member = statement
        .strip_prefix("module.exports.")
        .or_else(|| statement.strip_prefix("exports."))
        .and_then(|rest| strip_assignment(rest, name));
    if named_member == Some(name) { 2 } else { 0 }
}

/// The right side of `<target> = <value>` when `statement` starts with
/// exactly `target` and one plain `=`.
fn strip_assignment<'a>(statement: &'a str, target: &str) -> Option<&'a str> {
    let value = statement
        .strip_prefix(target)?
        .trim_start()
        .strip_prefix('=')?;
    (!value.starts_with(['=', '>'])).then(|| value.trim())
}

/// `1` when `members` is a list of bare identifiers that holds `name`
/// exactly once, else `0`.
fn shorthand_member_mentions(members: &str, name: &str) -> usize {
    let mut mentions = 0usize;
    for member in members.split(',') {
        let member = member.trim();
        if member.is_empty() {
            continue;
        }
        if !is_bare_identifier(member) {
            return 0;
        }
        if member == name {
            mentions += 1;
        }
    }
    usize::from(mentions == 1)
}
