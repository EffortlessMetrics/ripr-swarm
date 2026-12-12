//! A literal pytest row can establish both the input to a sequence-length
//! comparison and the expected result of the very call that consumes it.

use super::*;
use crate::analysis::language::python::{
    approx_band::parse_expression,
    doctest_eval,
    module_constants::{ModuleBindingFacts, body_bound_names},
    module_value,
    oracles::plain_dotted_name,
    related_tests::PythonRelationKind,
    source_facts::parse_module_result,
    source_utils::SourceText,
};
use rustpython_parser::ast::{self, Constant, Expr, Mod, Ranged, Stmt};

// Bound work per literal row. Unknown rows can coexist with a concrete witness.
const MAX_ITEMS: usize = 64;
const MAX_OUTPUT: usize = 4096;

pub(in crate::analysis::language::python) fn evidence(
    line: usize,
    new_line: &str,
    old_line: &str,
    owner: &PythonOwner,
    source: &str,
    candidates: &[PythonRelatedCandidate<'_>],
) -> Option<PythonBoundaryEvidence> {
    if !new_line.contains("len")
        || !old_line.contains("len")
        || !new_line.contains("==")
        || !candidates
            .iter()
            .any(|row| row.test.parametrized && row.test.body_text.contains('*'))
    {
        return None;
    }
    let (prefix, name, new_count) = changed_guard(new_line)?;
    let (old_prefix, old_name, old_count) = changed_guard(old_line)?;
    if prefix != old_prefix
        || name != old_name
        || old_count == new_count
        || owner.owner_kind != Some(OwnerKind::Function)
        || owner.term_facts.may_yield()
    {
        return None;
    }
    let Mod::Module(module) = parse_module_result(&owner.file, source).ok()? else {
        return None;
    };
    let index = SourceText::new(source);
    let function = module.body.iter().find_map(|stmt| match stmt {
        Stmt::FunctionDef(f)
            if f.name.as_str() == owner.name
                && index.line_for_offset(usize::from(f.range.start())) == owner.start_line =>
        {
            Some(f)
        }
        _ => None,
    })?;
    let (body, stringify) = sequence_body(function, &name)?;
    let module_bindings = ModuleBindingFacts::of(source, &module.body);
    let local_bindings = body_bound_names(&function.body)?;
    if !module_bindings.bound_once(&owner.name)
        || ["len", "list", "str"].iter().any(|builtin| {
            !module_bindings.unbound(builtin)
                || local_bindings.iter().any(|name| name == builtin)
                || function
                    .args
                    .args
                    .iter()
                    .any(|arg| arg.def.arg.as_str() == *builtin)
        })
    {
        return None;
    }
    let mut evidence = PythonBoundaryEvidence {
        activation: BoundaryActivation::Missing,
        observed_calls: Default::default(),
        discriminator: None,
        observed_values: Vec::new(),
        reason:
            "The readable starred pytest rows do not distinguish the two sequence-length branches."
                .to_string(),
    };
    let mut saw_row = false;
    let mut unread = false;
    let mut other_oracle = false;
    for candidate in candidates.iter().filter(|row| row.relation.uses_oracle()) {
        let [assertion] = candidate.test.assertions.as_slice() else {
            other_oracle = true;
            continue;
        };
        if assertion.oracle_strength != OracleStrength::Strong {
            continue;
        }
        let Some((arg, expected)) = splat_columns(candidate, owner) else {
            other_oracle = true;
            continue;
        };
        let Some(table) = &candidate.test.parametrize else {
            unread = true;
            continue;
        };
        for row in &table.cases {
            saw_row = true;
            let evaluated = (|| {
                let argument = row.get(&arg)?;
                let words = sequence_argument(argument, stringify)?;
                let target = match parse_expression(row.get(&expected)?)? {
                    Expr::Constant(c) => match c.value {
                        Constant::Str(s) => s,
                        _ => return None,
                    },
                    _ => return None,
                };
                let returned = |count| {
                    let expr = selected_return(body, &name, &index, line, count, words.len())?;
                    return_text(expr, &name, &words, 0)
                };
                let differs = (returned(old_count)? == target) != (returned(new_count)? == target);
                Some((differs, words.len()))
            })();
            match evaluated {
                Some((true, length)) => {
                    evidence.observed_calls.insert((
                        candidate.test.file.clone(),
                        assertion.line,
                        Some(assertion.text.trim().to_string()),
                    ));
                    evidence.observed_values.push(ValueFact {
                        file: Some(candidate.test.file.clone()),
                        line: assertion.line,
                        text: assertion.text.clone(),
                        value: format!("len({name}) = {length}"),
                        context: ValueContext::FunctionArgument,
                    });
                    evidence.activation = BoundaryActivation::Observed;
                    evidence.reason = format!(
                        "A literal pytest row passes {length} items through `*{arg}`; its exact comparison accepts only one of the return values selected by the old and new length tests."
                    );
                    return Some(evidence);
                }
                None => unread = true,
                _ => {}
            }
        }
    }
    if other_oracle {
        return None;
    }
    if unread {
        evidence.activation = BoundaryActivation::UnplacedSplat;
        evidence.reason = "A starred pytest argument or the return value selected for its length could not be resolved. Static evidence cannot decide whether the existing table distinguishes the edit.".to_owned();
    }
    (saw_row || unread).then_some(evidence)
}

/// Only the integer operand changes. Changing the enclosing control or its
/// indentation would also change the old owner tree.
fn changed_guard(line: &str) -> Option<(&str, String, usize)> {
    let statement = line.trim_start();
    let condition = statement
        .strip_prefix("if ")
        .or_else(|| statement.strip_prefix("elif "))?;
    let prefix = &line[..line.len() - condition.len()];
    let (name, length) =
        length_comparison(&parse_expression(condition.trim_end().strip_suffix(':')?)?)?;
    Some((prefix, name, length))
}

fn length_comparison(expr: &Expr) -> Option<(String, usize)> {
    let Expr::Compare(c) = expr else { return None };
    let ([ast::CmpOp::Eq], [Expr::Constant(k)]) = (c.ops.as_slice(), c.comparators.as_slice())
    else {
        return None;
    };
    let Constant::Int(n) = &k.value else {
        return None;
    };
    let Expr::Call(call) = &*c.left else {
        return None;
    };
    let [Expr::Name(name)] = call.args.as_slice() else {
        return None;
    };
    if !call.keywords.is_empty() || plain_dotted_name(&call.func).as_deref() != Some("len") {
        return None;
    }
    Some((name.id.to_string(), n.to_string().parse().ok()?))
}

fn sequence_body<'a>(function: &'a ast::StmtFunctionDef, name: &str) -> Option<(&'a [Stmt], bool)> {
    let args = &function.args;
    let [param] = args.args.as_slice() else {
        return None;
    };
    if !function.decorator_list.is_empty()
        || args.vararg.is_some()
        || args.kwarg.is_some()
        || !args.kwonlyargs.is_empty()
        || !args.posonlyargs.is_empty()
        || param.default.is_some()
    {
        return None;
    }
    let parameter = param.def.arg.as_str();
    let body = match function.body.as_slice() {
        [Stmt::Expr(stmt), tail @ ..] if matches!(&*stmt.value, Expr::Constant(c) if matches!(c.value, Constant::Str(_))) => {
            tail
        }
        other => other,
    };
    let [Stmt::Assign(assignment), rest @ ..] = body else {
        return (parameter == name).then_some((body, false));
    };
    let [Expr::Name(target)] = assignment.targets.as_slice() else {
        return None;
    };
    if target.id.as_str() != name {
        return None;
    }
    let maps_strings = match &*assignment.value {
        Expr::Call(call)
            if plain_dotted_name(&call.func).as_deref() == Some("list")
                && call.keywords.is_empty()
                && matches!(call.args.as_slice(), [Expr::Name(arg)] if arg.id.as_str() == parameter) =>
        {
            false
        }
        Expr::ListComp(comp) => {
            let [generator] = comp.generators.as_slice() else {
                return None;
            };
            let (Expr::Name(iterable), Expr::Name(item), Expr::Call(call)) =
                (&generator.iter, &generator.target, &*comp.elt)
            else {
                return None;
            };
            if iterable.id.as_str() != parameter
                || generator.is_async
                || !generator.ifs.is_empty()
                || plain_dotted_name(&call.func).as_deref() != Some("str")
                || !call.keywords.is_empty()
                || item.id.as_str() == "str"
                || !matches!(call.args.as_slice(),[Expr::Name(arg)] if arg.id==item.id)
            {
                return None;
            }
            true
        }
        _ => return None,
    };
    Some((rest, maps_strings))
}

fn splat_columns(
    candidate: &PythonRelatedCandidate<'_>,
    owner: &PythonOwner,
) -> Option<(String, String)> {
    let test = candidate.test;
    if !matches!(
        candidate.relation,
        PythonRelationKind::SyntacticCall | PythonRelationKind::ImportAliasCall
    ) {
        return None;
    }
    let Mod::Module(module) = parse_module_result(&test.file, &test.body_text).ok()? else {
        return None;
    };
    let [Stmt::FunctionDef(f)] = module.body.as_slice() else {
        return None;
    };
    let [Stmt::Assert(a)] = f.body.as_slice() else {
        return None;
    };
    let Expr::Compare(c) = &*a.test else {
        return None;
    };
    let ([ast::CmpOp::Eq], [other]) = (c.ops.as_slice(), c.comparators.as_slice()) else {
        return None;
    };
    let (call, expected) = match (&*c.left, other) {
        (Expr::Call(call), Expr::Name(name)) | (Expr::Name(name), Expr::Call(call)) => {
            (call, name.id.as_str())
        }
        _ => return None,
    };
    let [Expr::Starred(splat)] = call.args.as_slice() else {
        return None;
    };
    let Expr::Name(arg) = &*splat.value else {
        return None;
    };
    let signature = &f.args;
    if test.decorators.len() != 1
        || !test.parametrized
        || !signature.posonlyargs.is_empty()
        || !signature.kwonlyargs.is_empty()
        || signature.vararg.is_some()
        || signature.kwarg.is_some()
        || signature.args.len() != 2
        || !signature.args.iter().all(|param| {
            let name = param.def.arg.as_str();
            param.default.is_none()
                && (name == expected || name == arg.id.as_str())
                && test.takes_parametrize_value(name)
        })
        || test.parametrize.as_ref().is_some_and(|table| {
            table.argnames().len() != 2 || !table.binds(arg.id.as_str()) || !table.binds(expected)
        })
        || test.constant_rebinding.assigns_attribute(&owner.name)
    {
        return None;
    }
    let spellings = module_value::keep_unshadowed(
        test,
        super::super::related_tests::owner_module_callees(test, owner),
    );
    (call.keywords.is_empty()
        && spellings.contains(&plain_dotted_name(&call.func)?)
        && expected != arg.id.as_str())
    .then(|| (arg.id.to_string(), expected.to_string()))
}

fn sequence(expr: &Expr) -> Option<&[Expr]> {
    match expr {
        Expr::List(list) => Some(&list.elts),
        Expr::Tuple(tuple) => Some(&tuple.elts),
        _ => None,
    }
}

fn sequence_argument(text: &str, stringify: bool) -> Option<Vec<doctest_eval::Value>> {
    let outer = parse_expression(text)?;
    let [argument] = sequence(&outer)? else {
        return None;
    };
    let values = sequence(argument)?;
    if values.len() > MAX_ITEMS {
        return None;
    }
    values
        .iter()
        .map(|item| {
            let value = doctest_eval::literal(item)?;
            if matches!(&value, doctest_eval::Value::Str(s) if s.len() > MAX_OUTPUT) {
                return None;
            }
            if stringify {
                Some(doctest_eval::Value::Str(match value {
                    doctest_eval::Value::Str(s) => s,
                    other => other.repr()?,
                }))
            } else {
                Some(value)
            }
        })
        .collect()
}

fn selected_return<'a>(
    mut body: &'a [Stmt],
    name: &str,
    source: &SourceText<'_>,
    changed: usize,
    threshold: usize,
    length: usize,
) -> Option<&'a Expr> {
    while let Some((first, rest)) = body.split_first() {
        match first {
            Stmt::Return(ret) => return ret.value.as_deref(),
            Stmt::If(guard) => {
                let enter = if let Expr::UnaryOp(test) = &*guard.test {
                    matches!(test.op, ast::UnaryOp::Not).then_some(())?;
                    matches!(&*test.operand,Expr::Name(n) if n.id.as_str()==name).then_some(())?;
                    length == 0
                } else {
                    let (subject, bound) = length_comparison(&guard.test)?;
                    if subject != name {
                        return None;
                    }
                    let on_edit =
                        source.line_for_offset(usize::from(guard.test.range().start())) == changed;
                    length == if on_edit { threshold } else { bound }
                };
                let arm = if enter { &guard.body } else { &guard.orelse };
                body = if arm.is_empty() { rest } else { arm };
            }
            _ => return None,
        }
    }
    None
}

fn return_text(
    expr: &Expr,
    name: &str,
    words: &[doctest_eval::Value],
    depth: usize,
) -> Option<String> {
    if depth > 16 {
        return None;
    }
    let nested = |expr: &Expr| return_text(expr, name, words, depth + 1);
    let text = match expr {
        Expr::Constant(c) => match &c.value {
            Constant::Str(s) if s.len() <= MAX_OUTPUT => s.clone(),
            _ => return None,
        },
        Expr::JoinedStr(s) => {
            let mut out = String::new();
            for piece in &s.values {
                let part = nested(piece)?;
                if out.len().checked_add(part.len())? > MAX_OUTPUT {
                    return None;
                }
                out.push_str(&part);
            }
            out
        }
        Expr::FormattedValue(f)
            if f.conversion == ast::ConversionFlag::None && f.format_spec.is_none() =>
        {
            nested(&f.value)?
        }
        Expr::BinOp(op) if op.op == ast::Operator::Add => nested(&op.left)? + &nested(&op.right)?,
        Expr::Subscript(s) if matches!(&*s.value,Expr::Name(n) if n.id.as_str()==name) => {
            let doctest_eval::Value::Int(index) = doctest_eval::literal(&s.slice)? else {
                return None;
            };
            let index = if index < 0 {
                (words.len() as i128).checked_add(index)?
            } else {
                index
            };
            let doctest_eval::Value::Str(s) = words.get(usize::try_from(index).ok()?)? else {
                return None;
            };
            s.clone()
        }
        Expr::Call(c) => {
            let Expr::Attribute(attr) = &*c.func else {
                return None;
            };
            let [Expr::Subscript(s)] = c.args.as_slice() else {
                return None;
            };
            if !c.keywords.is_empty()
                || attr.attr.as_str() != "join"
                || !matches!(&*s.value,Expr::Name(n) if n.id.as_str()==name)
            {
                return None;
            }
            let separator = nested(&attr.value)?;
            let Expr::Slice(slice) = &*s.slice else {
                return None;
            };
            if slice.step.is_some() {
                return None;
            }
            let bound = |expr: Option<&Expr>, default| -> Option<usize> {
                let Some(expr) = expr else {
                    return Some(default);
                };
                let doctest_eval::Value::Int(i) = doctest_eval::literal(expr)? else {
                    return None;
                };
                let len = words.len() as i128;
                usize::try_from(if i < 0 { len.saturating_add(i) } else { i }.clamp(0, len)).ok()
            };
            let lo = bound(slice.lower.as_deref(), 0)?;
            let hi = bound(slice.upper.as_deref(), words.len())?.max(lo);
            let mut out = String::new();
            for (i, word) in words[lo..hi].iter().enumerate() {
                let doctest_eval::Value::Str(text) = word else {
                    return None;
                };
                if out.len() + text.len() + if i > 0 { separator.len() } else { 0 } > MAX_OUTPUT {
                    return None;
                }
                if i > 0 {
                    out.push_str(&separator);
                }
                out.push_str(text);
            }
            out
        }
        _ => return None,
    };
    (text.len() <= MAX_OUTPUT).then_some(text)
}
