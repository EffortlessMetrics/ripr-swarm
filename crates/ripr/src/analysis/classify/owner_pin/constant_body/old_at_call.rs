//! What a one-expression old body returned at one call.
//!
//! `Some(txt.len())` returned `Some(3)` for `label("abc")`, so
//! `assert_eq!(label("abc"), Some(4))` tells it from a new body of `Some(4)`.

use super::{Constant, expression, expression_constant};
use ra_ap_syntax::{
    AstNode, TextRange,
    ast::{self, HasArgList, HasName},
};

/// The old body's one expression and the owner's parameters, as name and type.
#[derive(Clone, Debug)]
pub(super) struct OldBody {
    text: String,
    parameters: Vec<(String, String)>,
}

impl OldBody {
    pub(super) fn read(definition: &str, before: &str) -> Option<Self> {
        let function = super::parse_clean_source_file_memoized(definition)?
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)?;
        let parameters = function
            .param_list()?
            .params()
            .map(|parameter| {
                let ast::Pat::IdentPat(name) = parameter.pat()? else {
                    return None;
                };
                Some((
                    name.name()?.text().to_string(),
                    parameter.ty()?.syntax().text().to_string(),
                ))
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            text: before.trim().trim_end_matches(';').to_string(),
            parameters,
        })
    }

    /// The constant this body gives for `call`, once each parameter is written
    /// as its argument.
    pub(super) fn at(&self, call: &str) -> Option<Constant> {
        let arguments = match expression(call)? {
            ast::Expr::CallExpr(call) => call.arg_list()?,
            ast::Expr::MethodCallExpr(call) => call.arg_list()?,
            _ => return None,
        };
        let arguments: Vec<String> = arguments
            .args()
            .map(|argument| argument.syntax().text().to_string())
            .collect();
        if arguments.len() != self.parameters.len() {
            return None;
        }
        let body = expression(&self.text)?;
        let start = body.syntax().text_range().start();
        let mut replaced: Vec<(TextRange, String)> = Vec::new();
        for node in body.syntax().descendants() {
            let Some(name) = ast::PathExpr::cast(node.clone())
                .and_then(|path| super::first_plain_segment(&path.path()?))
            else {
                continue;
            };
            let Some(((_, ty), argument)) = self
                .parameters
                .iter()
                .zip(&arguments)
                .find(|((parameter, _), _)| *parameter == name)
            else {
                continue;
            };
            let length = node
                .parent()
                .and_then(ast::MethodCallExpr::cast)
                .filter(|call| {
                    call.name_ref().is_some_and(|name| name.text() == "len")
                        && call
                            .arg_list()
                            .is_some_and(|list| list.args().next().is_none())
                });
            replaced.push(match length {
                Some(call) => {
                    // A `len` of the text itself, not of a type of the project.
                    let Constant::Text(text) = expression_constant(argument)? else {
                        return None;
                    };
                    if !["&str", "&'static str", "String", "&String"].contains(&ty.trim()) {
                        return None;
                    }
                    (call.syntax().text_range(), text.len().to_string())
                }
                None => (node.text_range(), format!("({argument})")),
            });
        }
        let mut text = body.syntax().text().to_string();
        for (range, value) in replaced.into_iter().rev() {
            let range = range - start;
            text.replace_range(usize::from(range.start())..usize::from(range.end()), &value);
        }
        expression_constant(&text)
    }
}
