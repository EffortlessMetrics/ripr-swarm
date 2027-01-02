//! Modules a file exports whole, and those it picks when it loads (#23599).
//!
//! ```js
//! if (process.type === 'renderer') {
//!   module.exports = require('./browser.js');
//! } else {
//!   module.exports = require('./node.js');
//! }
//! ```
//!
//! So do `cond ? require(a) : require(b)`, `impl = require(..)` in a branch,
//! a `try` with a fallback and `require(a)(..)`, which calls what it loads.
//! Which file a test gets depends on what runs,
//! so each one may lead on from here, and none is the name of the function.
//! `module.exports = require('./node.js')` alone passes the name on.

use super::{DEFAULT, Imported, ModuleNames, required};
use oxc_ast::ast::*;

impl ModuleNames {
    /// Reads what a top-level statement picks, beside its usual reading.
    pub(super) fn read_picked(&mut self, statement: &Statement<'_>) {
        match statement {
            Statement::VariableDeclaration(variables) => {
                for declarator in &variables.declarations {
                    if let BindingPattern::BindingIdentifier(name) = &declarator.id
                        && let Some(init) = &declarator.init
                        && required(init).is_none()
                    {
                        self.pick(name.name.as_str(), init);
                    }
                }
            }
            Statement::ExpressionStatement(statement) => {
                if let Expression::AssignmentExpression(assignment) = &statement.expression
                    && assignment.operator.is_assign()
                {
                    let one = required(&assignment.right).is_some();
                    self.read_picked_value(assignment, !one);
                }
            }
            statement => self.read_branch(statement),
        }
    }

    /// The assignments of a branch, at any depth of `if`, `try` and blocks.
    fn read_branch(&mut self, statement: &Statement<'_>) {
        match statement {
            Statement::ExpressionStatement(statement) => {
                if let Expression::AssignmentExpression(assignment) = &statement.expression
                    && assignment.operator.is_assign()
                {
                    self.read_picked_value(assignment, true);
                }
            }
            Statement::BlockStatement(block) => {
                block.body.iter().for_each(|it| self.read_branch(it));
            }
            Statement::IfStatement(branch) => {
                self.read_branch(&branch.consequent);
                branch.alternate.iter().for_each(|it| self.read_branch(it));
            }
            Statement::TryStatement(tried) => {
                tried.block.body.iter().for_each(|it| self.read_branch(it));
                let handler = tried.handler.iter().flat_map(|it| &it.body.body);
                handler.for_each(|it| self.read_branch(it));
            }
            _ => {}
        }
    }

    fn read_picked_value(&mut self, assignment: &AssignmentExpression<'_>, picked: bool) {
        let target = &assignment.left;
        if let AssignmentTarget::AssignmentTargetIdentifier(name) = target {
            if picked && name.name != "exports" {
                self.pick(name.name.as_str(), &assignment.right);
            }
            return;
        }
        let whole = target
            .as_member_expression()
            .is_some_and(|it| it.is_specific_member_access("module", "exports"));
        // `exports.a = ..` before it leaves two objects to choose from.
        if !whole || self.esm || !self.commonjs && !self.exports.is_empty() {
            return;
        }
        for source in sources_of(&assignment.right) {
            // A module that is exported without a local name.
            let local = format!("?{source}");
            self.commonjs = true;
            self.exports.push((DEFAULT.to_string(), local.clone()));
            self.import_whole(local, source, picked);
        }
    }

    /// Notes each module that the name `local` may hold.
    fn pick(&mut self, local: &str, value: &Expression<'_>) {
        for source in sources_of(value) {
            self.import_whole(local.to_string(), source, true);
        }
    }

    fn import_whole(&mut self, local: String, source: &str, picked: bool) {
        if picked {
            self.picked.insert(local.clone());
        }
        self.imports.push(Imported {
            local,
            imported: None,
            source: source.to_string(),
        });
    }
}

/// `a` and `b` of `cond ? require(a) : require(b)`, `a` of `require(a)(..)`.
fn sources_of<'e>(value: &'e Expression<'_>) -> Vec<&'e str> {
    match value.get_inner_expression() {
        Expression::ConditionalExpression(choice) => {
            let mut sources = sources_of(&choice.consequent);
            sources.extend(sources_of(&choice.alternate));
            sources
        }
        Expression::LogicalExpression(choice) => {
            let mut sources = sources_of(&choice.left);
            sources.extend(sources_of(&choice.right));
            sources
        }
        // What a module's function gives back when the file loads:
        // `require("./common")(exports)`.
        Expression::CallExpression(call) if required(&call.callee).is_some() => {
            required(&call.callee).into_iter().collect()
        }
        value => required(value).into_iter().collect(),
    }
}
