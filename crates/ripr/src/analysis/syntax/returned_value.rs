//! Whether a new test could call a function by name and read back a value
//! (#20755).

use super::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, TextSize,
    ast::{self, HasName},
};

/// `true` when the function named `name`, whose verbatim text `definition`
/// starts on or after 1-based `start_line` of `source`, declares a returned
/// value (not `()`, `!` or none) and is written at item level: no block holds
/// it, neither another function's body nor a `const` initializer. `false` for
/// anything else, including a file that does not parse cleanly.
pub(crate) fn item_level_fn_returns_a_value(
    source: &str,
    definition: &str,
    start_line: usize,
    name: &str,
) -> bool {
    declared(source, definition, start_line, name).is_some()
}

fn declared(source: &str, definition: &str, start_line: usize, name: &str) -> Option<()> {
    let line_start: usize = source
        .split_inclusive('\n')
        .take(start_line.checked_sub(1)?)
        .map(str::len)
        .sum();
    let definition = definition.trim_start();
    if definition.is_empty() {
        return None;
    }
    let offset = line_start + source.get(line_start..)?.find(definition)?;
    let parse = parse_clean_source_file_memoized(source)?;
    let token = parse
        .tree()
        .syntax()
        .token_at_offset(TextSize::try_from(offset).ok()?)
        .right_biased()?;
    let function = token
        .parent_ancestors()
        .find_map(ast::Fn::cast)
        .filter(|function| function.name().is_some_and(|found| found.text() == name))?;
    let returned = function.ret_type()?.ty()?;
    let returns_nothing = match &returned {
        ast::Type::NeverType(_) => true,
        ast::Type::TupleType(tuple) => tuple.fields().next().is_none(),
        _ => false,
    };
    let inside_a_block = function
        .syntax()
        .ancestors()
        .skip(1)
        .any(|node| ast::BlockExpr::can_cast(node.kind()));
    (!returns_nothing && !inside_a_block).then_some(())
}

#[cfg(test)]
mod tests;
