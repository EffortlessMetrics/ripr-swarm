//! #22613: a `pub use` whose path starts at a module beside it.
//!
//! `mod file; pub use file::free;` hands on the library's own item: in a
//! `use` path the module declared in the same scope comes before an outside
//! crate of the same name. The foreign-export check reads only paths rooted
//! at `crate`, `self` or `super`, so such a path is handed to it with the
//! `self::` it stands for. A scope that does not plainly declare the module
//! leaves the path as written, which the check takes for an outside crate.

use super::{declared_module_names, has_cfg_attr, parse_clean_source_file, public_use_ranges};
use ra_ap_syntax::{AstNode, SyntaxNode, ast, ast::HasName};

/// The `use ..;` text of every `pub use` declaration in `source`, with
/// `self::` written before a path that starts at a module its own scope
/// declares. In edition 2015 (`paths_start_at_the_root`) a relative path starts
/// at the crate root, so there only a `use` written at the top level of the
/// crate root file counts.
pub(super) fn library_public_uses(
    source: &str,
    is_crate_root: bool,
    paths_start_at_the_root: impl Fn() -> bool,
) -> Vec<String> {
    let ranges = public_use_ranges(source);
    let mut relative = ranges
        .iter()
        .filter_map(|range| first_module(&source[range.clone()]))
        .peekable();
    let readable = relative.peek().is_some() && {
        let declared = declared_module_names(source);
        relative.any(|name| declared.contains(&name))
    };
    let parse = readable.then(|| parse_clean_source_file(source)).flatten();
    ranges
        .into_iter()
        .map(|range| {
            let statement = &source[range.clone()];
            let local =
                parse
                    .as_ref()
                    .zip(first_module(statement))
                    .is_some_and(|(parse, module)| {
                        use_scope(&parse.tree(), range.start).is_some_and(|scope| {
                            plainly_declares(&scope, module)
                                && (is_crate_root && ast::SourceFile::can_cast(scope.kind())
                                    || !paths_start_at_the_root())
                        })
                    });
            match statement.strip_prefix("use").filter(|_| local) {
                Some(path) => format!("use self::{}", path.trim_start()),
                None => statement.to_string(),
            }
        })
        .collect()
}

/// The first segment of `use first::..`, when it is a plain name followed by
/// more path and is not `crate`, `self` or `super`.
fn first_module(statement: &str) -> Option<&str> {
    let (first, _) = statement.strip_prefix("use")?.split_once("::")?;
    let first = first.trim();
    (!matches!(first, "" | "crate" | "self" | "super")
        && first
            .chars()
            .all(|character| character == '_' || character.is_alphanumeric()))
    .then_some(first)
}

/// The node whose items include the `use` declaration that starts at
/// `use_at`: the file, or the body of an inline module.
fn use_scope(file: &ast::SourceFile, use_at: usize) -> Option<SyntaxNode> {
    file.syntax()
        .descendants()
        .filter_map(ast::Use::cast)
        .find(|item| {
            item.use_token()
                .is_some_and(|token| usize::from(token.text_range().start()) == use_at)
        })?
        .syntax()
        .parent()
        .filter(|scope| {
            ast::SourceFile::can_cast(scope.kind()) || ast::ItemList::can_cast(scope.kind())
        })
}

/// Whether every `mod name` among the items of `scope`, and at least one, is
/// written without a `cfg`, on it or inside its braces: with the module compiled out, the path would name
/// an outside crate.
fn plainly_declares(scope: &SyntaxNode, name: &str) -> bool {
    let mut declarations = scope
        .children()
        .filter_map(ast::Module::cast)
        .filter(|module| module.name().is_some_and(|written| written.text() == name))
        .peekable();
    declarations.peek().is_some()
        && declarations.all(|module| {
            !has_cfg_attr(&module) && !module.item_list().is_some_and(|items| has_cfg_attr(&items))
        })
}

#[cfg(test)]
mod tests;
