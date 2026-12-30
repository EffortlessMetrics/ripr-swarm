//! Tells a use of a type's name from a declaration of it (#21430).
//!
//! `unit_struct_value` reads the spellings of a name as text and refuses any
//! it cannot place. `r: &Request`, `-> Request`, `Vec<Request>` and
//! `run(Request)` are such spellings, and none of them can give the name
//! another meaning. The parser says which of them a spelling is.

use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{AstNode, TextSize, ast};

/// Whether every one of `offsets` in `source` spells `name` in the path of a
/// type or of an expression. A pattern binds the name, a `use` imports it and
/// an item declares it, so those are not uses; neither is macro input, which
/// is not parsed here, nor anything in a file with a syntax error.
pub(super) fn all_only_use(source: &str, name: &str, offsets: &[usize]) -> bool {
    if offsets.is_empty() {
        return true;
    }
    let Some(parse) = parse_clean_source_file_memoized(source) else {
        return false;
    };
    let root = parse.tree();
    offsets.iter().all(|&offset| {
        u32::try_from(offset)
            .ok()
            .and_then(|offset| {
                root.syntax()
                    .token_at_offset(TextSize::from(offset))
                    .right_biased()
            })
            .filter(|token| token.text() == name)
            .and_then(|token| token.parent())
            .and_then(ast::NameRef::cast)
            .and_then(|name_ref| name_ref.syntax().parent())
            .and_then(ast::PathSegment::cast)
            .and_then(|segment| segment.syntax().parent())
            .and_then(ast::Path::cast)
            .and_then(|path| path.top_path().syntax().parent())
            .is_some_and(|parent| {
                ast::PathType::can_cast(parent.kind()) || ast::PathExpr::can_cast(parent.kind())
            })
    })
}
