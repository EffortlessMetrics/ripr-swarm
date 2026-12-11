//! A registered collection hook can filter the entire session's item list,
//! including files outside the directory containing its conftest.

use rustpython_parser::ast::{self, Expr, Stmt};
use rustpython_parser::{Mode, Tok, lexer::lex};
use std::path::Path;

pub(super) const HOOK: &str = "pytest_collection_modifyitems";
pub(super) const CONTROL: &str = "pytest.collection(pytest_collection_modifyitems)";

#[derive(Clone)]
pub(super) enum ItemFilter {
    Filename(String),
    Keyword,
}

impl ItemFilter {
    pub(super) fn may_remove(&self, file: &Path) -> bool {
        match self {
            Self::Filename(name) => file.file_name().is_some_and(|file| file == name.as_str()),
            // Pytest keywords include parent nodes and marks added by plugins.
            Self::Keyword => true,
        }
    }

    pub(super) fn from_module(source: &str, module: &[Stmt]) -> Option<Self> {
        if !source.contains(HOOK) {
            return None;
        }
        let hook = module.iter().find_map(|stmt| match stmt {
            Stmt::FunctionDef(hook) if hook.name.as_str() == HOOK => Some(hook),
            _ => None,
        })?;
        // Do not credit an earlier definition after a visible rebind. Strings
        // and comments containing the hook name do not change its binding.
        if lex(source, Mode::Module)
            .flatten()
            .filter(|(token, _)| matches!(token, Tok::Name { name } if name == HOOK))
            .take(2)
            .count()
            != 1
            || !hook.decorator_list.is_empty()
            || !hook.args.posonlyargs.is_empty()
            || hook.args.vararg.is_some()
            || hook.args.kwarg.is_some()
            || !hook.args.kwonlyargs.is_empty()
            || !hook
                .args
                .args
                .iter()
                .any(|arg| arg.def.arg.as_str() == "items")
            || !hook.args.args.iter().all(|arg| {
                arg.default.is_none()
                    && matches!(arg.def.arg.as_str(), "items" | "session" | "config")
            })
        {
            return None;
        }
        // Only the whole-list replacement by this single filtered copy is
        // known to remove items. A sort, a notification or a later restore is
        // a different operation.
        let [Stmt::Assign(assign)] = hook.body.as_slice() else {
            return None;
        };
        let [Expr::Subscript(target)] = assign.targets.as_slice() else {
            return None;
        };
        if !name_is(&target.value, "items")
            || !matches!(&*target.slice, Expr::Slice(slice) if slice.lower.is_none() && slice.upper.is_none() && slice.step.is_none())
        {
            return None;
        }
        let Expr::ListComp(list) = &*assign.value else {
            return None;
        };
        let [generator] = list.generators.as_slice() else {
            return None;
        };
        let Expr::Name(item) = &generator.target else {
            return None;
        };
        if generator.is_async
            || !name_is(&generator.iter, "items")
            || !name_is(&list.elt, item.id.as_str())
        {
            return None;
        }
        let [Expr::Compare(keep)] = generator.ifs.as_slice() else {
            return None;
        };
        let [right] = keep.comparators.as_slice() else {
            return None;
        };
        match keep.ops.as_slice() {
            [ast::CmpOp::NotEq] => {
                let path = attribute_receiver(&keep.left, "name")?;
                if !name_is(attribute_receiver(path, "path")?, item.id.as_str()) {
                    return None;
                }
                Some(Self::Filename(string_literal(right)?.to_owned()))
            }
            [ast::CmpOp::NotIn] => {
                string_literal(&keep.left)?;
                name_is(attribute_receiver(right, "keywords")?, item.id.as_str())
                    .then_some(Self::Keyword)
            }
            _ => None,
        }
    }
}

fn name_is(expr: &Expr, name: &str) -> bool {
    matches!(expr, Expr::Name(node) if node.id.as_str() == name)
}

fn attribute_receiver<'a>(expr: &'a Expr, name: &str) -> Option<&'a Expr> {
    match expr {
        Expr::Attribute(node) if node.attr.as_str() == name => Some(&node.value),
        _ => None,
    }
}

fn string_literal(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Constant(node) => match &node.value {
            ast::Constant::Str(value) => Some(value),
            _ => None,
        },
        _ => None,
    }
}
