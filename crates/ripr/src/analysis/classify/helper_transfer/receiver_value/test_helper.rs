//! A receiver that a test builds through a helper of its own module, and a
//! limit it names by a constant of that module (#23677, RIPR-SPEC-0158).
//!
//! ```text
//! const LIMIT: u32 = 5;
//! fn cap_of(limit: u32) -> Cap { Cap::new(limit) }
//!
//! #[test]
//! fn t() { let cap = cap_of(LIMIT); assert_eq!(cap.over(LIMIT), false); }
//! ```
//!
//! `cap_of(LIMIT)` reads as `Cap::new(5)`, which the ordinary receiver reader
//! then evaluates. Every other shape answers `None`:
//!
//! - the helper and the constant stand in the test's own module, are the only
//!   items of their name in the file, and carry no attribute that may drop or
//!   rewrite them;
//! - the helper is a plain function whose whole body is one expression, and
//!   that expression names nothing but its parameters, paths of two or more
//!   segments and struct fields;
//! - every argument is an integer literal, or a name the test or its module
//!   binds to one;
//! - the test holds no item, closure or pattern of the helper's name, and no
//!   `use`.

use super::record::{attribute_keeps_fields, integer_literal};
use super::{RustIndex, is_identifier};
use crate::analysis::facts::{FunctionContainer, TestSummary};
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{
    AstNode, SyntaxNode,
    ast::{self, HasArgList, HasAttrs, HasGenericParams, HasModuleItem, HasName},
};

/// The items beside one test function.
pub(in crate::analysis::classify) struct TestModule {
    file: ast::SourceFile,
    test: ast::Fn,
    module: SyntaxNode,
}

impl TestModule {
    /// `None` for a test whose function is not found once in its file, or that
    /// brings names in by a `use` or an item of its own. A test at the top of
    /// the owner's file stands beside production code, and is not read.
    pub(in crate::analysis::classify) fn of(
        index: &RustIndex,
        test: &TestSummary,
        owner_file: &std::path::Path,
    ) -> Option<Self> {
        let source = &index.files().get(&test.file)?.source;
        let file = parse_clean_source_file(source)?.tree();
        let line_of = |at: ra_ap_syntax::TextSize| {
            source
                .get(..usize::from(at))
                .map_or(0, |before| before.matches('\n').count() + 1)
        };
        let mut found = file
            .syntax()
            .descendants()
            .filter_map(ast::Fn::cast)
            .filter(|function| {
                let range = function.syntax().text_range();
                named(function, &test.name)
                    && line_of(range.start()) <= test.end_line
                    && line_of(range.end()) >= test.start_line
            });
        let (Some(function), None) = (found.next(), found.next()) else {
            return None;
        };
        let module = function.syntax().parent()?;
        if test.file == owner_file && ast::SourceFile::can_cast(module.kind())
            || function.body()?.syntax().descendants().any(|node| {
                ast::Item::can_cast(node.kind()) && !ast::MacroCall::can_cast(node.kind())
            })
        {
            return None;
        }
        Some(Self {
            file,
            test: function,
            module,
        })
    }

    /// The one item of the file called `name`, when it stands beside the test.
    fn sole<T: AstNode + HasName + HasAttrs>(&self, name: &str) -> Option<T> {
        let mut items = self
            .file
            .syntax()
            .descendants()
            .filter_map(ast::Item::cast)
            .filter(|item| item_is_named(item, name));
        let (Some(item), None) = (items.next(), items.next()) else {
            return None;
        };
        let item = T::cast(item.syntax().clone())?;
        (item.syntax().parent().as_ref() == Some(&self.module)
            && item
                .attrs()
                .all(|attribute| attribute_keeps_fields(&attribute)))
        .then_some(item)
    }

    /// The value of the integer constant `name` beside the test.
    pub(in crate::analysis::classify) fn constant(&self, name: &str) -> Option<String> {
        if self.test_binds(name) {
            return None;
        }
        integer_literal(
            &self
                .sole::<ast::Const>(name)?
                .body()?
                .syntax()
                .text()
                .to_string(),
        )
    }

    /// The expression that `receiver`, a call of a helper beside the test,
    /// stands for, with the values of its arguments in place.
    pub(in crate::analysis::classify) fn built(
        &self,
        receiver: &str,
        binding: &dyn Fn(&str) -> Option<String>,
    ) -> Option<String> {
        let (name, _) = receiver.trim().split_once('(')?;
        if !is_identifier(name) || !receiver.trim().ends_with(')') {
            return None;
        }
        let helper = self.sole::<ast::Fn>(name)?;
        if helper.async_token().is_some()
            || helper.unsafe_token().is_some()
            || helper.generic_param_list().is_some()
            || self.test_binds(name)
        {
            return None;
        }
        let call = parse_clean_source_file(&format!("fn __call() {{ {receiver} }}"))?.tree();
        let Some(ast::Item::Fn(call)) = call.items().next() else {
            return None;
        };
        let Some(ast::Expr::CallExpr(call)) = sole_expression(&call) else {
            return None;
        };
        let arguments: Vec<String> = call
            .arg_list()?
            .args()
            .map(|argument| {
                let text = argument.syntax().text().to_string();
                integer_literal(&text).or_else(|| binding(&text))
            })
            .collect::<Option<_>>()?;
        let parameters: Vec<String> = helper
            .param_list()?
            .params()
            .map(|parameter| match parameter.pat()? {
                ast::Pat::IdentPat(pattern)
                    if parameter.attrs().next().is_none()
                        && pattern.ref_token().is_none()
                        && pattern.mut_token().is_none()
                        && pattern.pat().is_none() =>
                {
                    Some(pattern.name()?.text().to_string())
                }
                _ => None,
            })
            .collect::<Option<_>>()?;
        if parameters.len() != arguments.len() {
            return None;
        }
        let built = sole_expression(&helper)?;
        let start = built.syntax().text_range().start();
        let mut text = built.syntax().text().to_string();
        let mut names: Vec<ast::PathExpr> = built
            .syntax()
            .descendants()
            .filter_map(ast::PathExpr::cast)
            .filter(|path| is_identifier(&path.syntax().text().to_string()))
            .collect();
        names.reverse();
        for path in names {
            let name = path.syntax().text().to_string();
            // The callee of `Cap(limit)` is the type.
            let is_callee = path
                .syntax()
                .parent()
                .and_then(ast::CallExpr::cast)
                .is_some_and(|call| {
                    call.expr()
                        .is_some_and(|callee| callee.syntax() == path.syntax())
                });
            let position = parameters.iter().position(|parameter| *parameter == name);
            if is_callee && position.is_none() && name.starts_with(char::is_uppercase) {
                continue;
            }
            let value = &arguments[position.filter(|_| !is_callee)?];
            let shorthand = path
                .syntax()
                .parent()
                .and_then(ast::RecordExprField::cast)
                .is_some_and(|field| field.colon_token().is_none());
            let value = if shorthand {
                format!("{name}: {value}")
            } else {
                value.clone()
            };
            let range = path.syntax().text_range() - start;
            text.replace_range(usize::from(range.start())..usize::from(range.end()), &value);
        }
        Some(text)
    }

    /// Whether the test gives `name` another meaning than the module's.
    fn test_binds(&self, name: &str) -> bool {
        self.test
            .syntax()
            .descendants()
            .filter_map(ast::IdentPat::cast)
            .any(|pattern| named(&pattern, name))
    }
}

/// The expression that is the whole body of `function`.
fn sole_expression(function: &ast::Fn) -> Option<ast::Expr> {
    let body = function.body()?.stmt_list()?;
    if body.statements().next().is_some() || body.attrs().next().is_some() {
        return None;
    }
    body.tail_expr()
}

fn named(item: &impl HasName, name: &str) -> bool {
    item.name()
        .is_some_and(|found| found.text().trim_start_matches("r#") == name)
}

fn item_is_named(item: &ast::Item, name: &str) -> bool {
    item.syntax()
        .children()
        .find_map(ast::Name::cast)
        .is_some_and(|found| found.text().trim_start_matches("r#") == name)
}

/// The body of `test` with the bodies of the functions of its file that it
/// names: what they build is what the test runs.
pub(in crate::analysis::classify) fn with_named_helpers(
    index: &RustIndex,
    test: &TestSummary,
) -> String {
    let mut text = test.body.to_string();
    let Some(facts) = index.files().get(&test.file) else {
        return text;
    };
    let named = |name: &str| {
        test.body
            .split(|ch: char| !ch.is_alphanumeric() && ch != '_')
            .any(|word| word == name)
    };
    for function in facts.functions.iter() {
        if function.start_line != test.start_line
            && matches!(function.item.container, FunctionContainer::Free)
            && named(&function.name)
        {
            text.push('\n');
            text.push_str(&function.body);
        }
    }
    text
}
