//! `try` statements: which `except` takes what a run raised.

use super::super::exception_variant::builtin_exception_ancestors;
use super::raised::{Raised, is_built_in};
use super::{Exit, Expr, Locals, Names, Ranged, Run, ast};

impl Run<'_, '_> {
    /// Runs a `try` statement. What a run cannot read ends it, as everywhere;
    /// only an exception it knows by name comes to a handler.
    pub(super) fn tried(
        &mut self,
        tried: &ast::StmtTry,
        names: &mut Names,
        locals: &Locals,
    ) -> Option<Exit> {
        let walked = self.walked.len();
        let mut ended = self.block(&tried.body, names, locals);
        if matches!(ended, Some(Exit::Through)) {
            ended = self.block(&tried.orelse, names, locals);
        } else if ended.is_none() {
            let raised = self.raised.take()?;
            self.walked.truncate(walked);
            ended = self.handled(&tried.handlers, raised, names, locals);
        }
        if tried.finalbody.is_empty() {
            return ended;
        }
        let raised = self.raised.take();
        if ended.is_none() && raised.is_none() {
            return None;
        }
        self.walked.truncate(walked);
        // Its own `return`, or what it raises, stands in for the rest.
        match self.block(&tried.finalbody, names, locals)? {
            Exit::Through => {
                self.raised = raised;
                ended
            }
            left => Some(left),
        }
    }

    fn handled(
        &mut self,
        handlers: &[ast::ExceptHandler],
        raised: Raised,
        names: &mut Names,
        locals: &Locals,
    ) -> Option<Exit> {
        for handler in handlers {
            let ast::ExceptHandler::ExceptHandler(handler) = handler;
            let start = usize::from(handler.range.start());
            let end = handler
                .type_
                .as_ref()
                .map_or(start + "except".len(), |kind| {
                    usize::from(kind.range().end())
                });
            self.module.runs(start..end);
            let takes = match &handler.type_ {
                None => true,
                Some(kind) => self.takes(kind, raised.class(), names, locals)?,
            };
            if !takes {
                continue;
            }
            // The name is bound to an object no value here stands for, so
            // reading it ends the run.
            let name = handler.name.as_ref().map(ToString::to_string);
            if let Some(name) = &name {
                names.remove(name);
            }
            self.caught.push((name, raised));
            let ended = self.block(&handler.body, names, locals);
            self.caught.pop();
            return ended;
        }
        self.raised = Some(raised);
        None
    }

    /// Whether `except kind:` takes an exception of the class `raised`.
    fn takes(&mut self, kind: &Expr, raised: &str, names: &Names, locals: &Locals) -> Option<bool> {
        match kind {
            Expr::Tuple(kinds) => {
                let mut any = false;
                for kind in &kinds.elts {
                    any |= self.takes(kind, raised, names, locals)?;
                }
                Some(any)
            }
            Expr::Name(kind) => {
                let kind = kind.id.as_str();
                let known = &self.module.names;
                if names.contains_key(kind) || locals.bound.iter().any(|bound| bound == kind) {
                    return None;
                }
                self.read.insert(kind.to_string());
                if is_built_in(raised) != known.unbound(raised) {
                    return None;
                }
                if kind == raised {
                    return Some(true);
                }
                if !is_built_in(raised) || !known.unbound(kind) {
                    // The bases of a class of the module are not read.
                    return None;
                }
                // Each class `is_built_in` lists stands below `Exception`.
                if matches!(kind, "Exception" | "BaseException") {
                    return Some(true);
                }
                let above = builtin_exception_ancestors(raised)
                    .or((raised == "Exception").then_some(&[]))?;
                builtin_exception_ancestors(kind).map(|_| above.contains(&kind))
            }
            _ => None,
        }
    }
}
