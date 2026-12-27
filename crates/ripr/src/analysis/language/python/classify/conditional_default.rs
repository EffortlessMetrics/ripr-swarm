//! A default used only as an indexed lookup fallback needs one asserted call
//! that both omits it and exhausts the sequence (#5573). Unreadable inputs
//! cannot show a miss, so withhold exposure without generating a repair.

#[cfg(test)]
mod tests;

use super::super::arm_activation::builtin_names_intact;
use super::super::assertion_selection::{PythonAssertionFocus, select_relevant_assertion};
use super::super::boundary::{
    CallRow, owner_call_names, owner_call_rows_for_candidate, unrebound_constants,
};
use super::super::module_constants::ModuleBindingFacts;
use super::super::no_behavior::ChangedDefaultParam;
use super::super::range_activation::{
    direct_pin, owner_source_slice, plain_argument, valid_owner_call_with,
};
use super::super::related_tests::PythonRelatedCandidate;
use super::super::source_facts::parse_module_result;
use super::super::static_limits::PythonStaticLimit;
use super::super::{PythonOwner, expr_full_name};
use crate::domain::{OracleStrength, StaticLimitKind};
use rustpython_parser::ast::{self, Expr, Mod, Stmt};

pub(super) fn fallback_limit(
    changed: &[ChangedDefaultParam],
    owner: &PythonOwner,
    source: &str,
    candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<PythonStaticLimit> {
    let [changed] = changed else { return None };
    let snippet = owner_source_slice(owner, source)?;
    let Mod::Module(module) = parse_module_result(&owner.file, &snippet).ok()? else {
        return None;
    };
    let [Stmt::FunctionDef(function)] = module.body.as_slice() else {
        return None;
    };
    let result = match function.body.as_slice() {
        [Stmt::Return(ret)] => ret,
        [Stmt::Expr(doc), Stmt::Return(ret)] if matches!(doc.value.as_ref(), Expr::Constant(c) if matches!(c.value, ast::Constant::Str(_))) => {
            ret
        }
        _ => return None,
    };
    let default = changed.name.as_str();
    let lookup = lookup_fallback(result.value.as_deref()?, default)?;
    let constants = unrebound_constants(owner, candidates);
    let witnessed = candidates.iter().any(|candidate| {
        let Some(assertion) =
            select_relevant_assertion(&candidate.test.assertions, Some(focus)).assertion()
        else {
            return false;
        };
        if assertion.oracle_strength.rank() < OracleStrength::Strong.rank() {
            return false;
        }
        let Some(rows) = owner_call_rows_for_candidate(owner, &constants, candidate) else {
            return false;
        };
        rows.iter().any(|row| {
            row.line == assertion.line
                && lookup.reached(row, default)
                && direct_pin(&row.text, candidate.test, |value, expected| {
                    let (Expr::Call(call), Expr::Constant(_)) = (value, expected) else {
                        return None;
                    };
                    let name = expr_full_name(&call.func)?;
                    (owner_call_names(owner, candidate.test, false).contains(&name)
                        && valid_owner_call_with(owner, call, sequence_argument))
                    .then_some(())
                })
                .is_some()
        })
    }) && lookup.names_intact(owner, source);
    (!witnessed).then(|| PythonStaticLimit {
        kind: StaticLimitKind::UnsupportedSyntax,
        evidence: format!("static_limit unsupported_syntax: unconfirmed lookup fallback for `{default}`"),
        missing: format!("Static limit `unsupported_syntax`: no strong Python assertion confirms that an indexed lookup returns the changed default `{default}`. Check the result of a call that omits `{default}` and requests an item past the end of the sequence."),
    })
}

fn sequence_argument(value: &Expr) -> bool {
    match value {
        Expr::List(list) => list.elts.iter().all(plain_argument),
        Expr::Tuple(tuple) => tuple.elts.iter().all(plain_argument),
        _ => plain_argument(value),
    }
}

struct Lookup<'a> {
    items: &'a str,
    index: &'a str,
    builtin: &'static str,
}

impl Lookup<'_> {
    fn reached(&self, row: &CallRow, default: &str) -> bool {
        let Some(items) = row.elements.get(self.items) else {
            return false;
        };
        row.bindings
            .get(default)
            .is_some_and(|binding| binding.from_default)
            && row
                .bindings
                .get(self.index)
                .and_then(|binding| binding.value.parse::<usize>().ok())
                .is_some_and(|index| index >= items.len() && index <= isize::MAX as usize)
    }

    fn names_intact(&self, owner: &PythonOwner, source: &str) -> bool {
        if !builtin_names_intact(owner, source, &[self.builtin]) {
            return false;
        }
        if self.builtin == "len" {
            return true;
        }
        // Only itertools.islice has the exhaustion rule used here.
        owner.imports.iter().any(|import| {
            import.source_module == "itertools"
                && import.imported == "islice"
                && import.alias == "islice"
        }) && !owner.parameters.iter().any(|param| param.name == "islice")
            && matches!(parse_module_result(&owner.file, source), Ok(Mod::Module(module))
                if ModuleBindingFacts::of(source, &module.body)
                    .bound_once("islice"))
    }
}

fn name(expr: &Expr) -> Option<&str> {
    let Expr::Name(value) = expr else { return None };
    Some(value.id.as_str())
}

fn args<'a>(expr: &'a Expr, target: &str) -> Option<&'a [Expr]> {
    let Expr::Call(call) = expr else { return None };
    (call.keywords.is_empty() && name(&call.func)? == target).then_some(&call.args)
}

fn lookup_fallback<'a>(expr: &'a Expr, default: &str) -> Option<Lookup<'a>> {
    if let Expr::IfExp(choice) = expr {
        // items[i] if i < len(items) else default
        let Expr::Subscript(item) = choice.body.as_ref() else {
            return None;
        };
        let Expr::Compare(test) = choice.test.as_ref() else {
            return None;
        };
        let ([ast::CmpOp::Lt], [bound]) = (test.ops.as_slice(), test.comparators.as_slice()) else {
            return None;
        };
        let [sequence] = args(bound, "len")? else {
            return None;
        };
        let items = name(sequence)?;
        let index = name(&test.left)?;
        return (name(&choice.orelse)? == default
            && name(&item.value)? == items
            && name(&item.slice)? == index)
            .then_some(Lookup {
                items,
                index,
                builtin: "len",
            });
    }
    // next(islice(items, i, None), default)
    let [iterator, fallback] = args(expr, "next")? else {
        return None;
    };
    let [items, index, Expr::Constant(stop)] = args(iterator, "islice")? else {
        return None;
    };
    (name(fallback)? == default && matches!(stop.value, ast::Constant::None)).then_some(Lookup {
        items: name(items)?,
        index: name(index)?,
        builtin: "next",
    })
}
