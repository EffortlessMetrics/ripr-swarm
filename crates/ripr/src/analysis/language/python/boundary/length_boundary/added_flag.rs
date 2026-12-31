//! A flag added beside the same length comparison (#22359). The comparison
//! can mask the flag. Evaluate both parts on the same call, then let the
//! two-return reader check the actual assertion and the other calls in its test.

use super::{
    CallRow, LengthTest, ModuleBindingFacts, PythonOwner, ValueContext, ValueFact, owner_function,
    parse_module_result, row_length,
};
use crate::analysis::language::python::arm_activation::builtin_names_intact;
use crate::analysis::language::python::module_parse::parse_module_shared;
use crate::analysis::language::python::module_value::{
    ForeignWrites, mentions_reflection, names_may_differ,
};
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};

/// Check that the function, its defaults and the builtins still have the
/// bindings used to evaluate a literal length on this call.
pub(super) fn intact_bindings(
    (owner, owners): (&PythonOwner, &[PythonOwner]),
    source: &str,
    builtins: &[&str],
    earlier: Option<&ForeignWrites>,
) -> Option<()> {
    if names_may_differ(source) || !builtin_names_intact(owner, source, builtins) {
        return None;
    }
    // An imported module can replace a builtin or discover the function
    // without spelling its name. Python also normalizes identifiers in
    // other files, including the test class's assertion method.
    let module_owner = owners
        .iter()
        .find(|other| other.is_module_owner() && other.file == owner.file)?;
    // A multiline target can shadow a builtin without an assignment on
    // the line naming it. Check all module bindings, including later ones.
    let parsed = parse_module_shared(&owner.file, source).ok()?;
    let Mod::Module(module) = parsed.as_ref() else {
        return None;
    };
    let bindings = ModuleBindingFacts::of(source, &module.body);
    // The parameter list for call binding omits *args and **kwargs, but
    // either name can still hide len or bool inside the function.
    let args = &owner_function(&module.body, source, owner)?.args;
    // Keyword-only defaults live in a mutable dict. Reflective code
    // can update that dict without assigning the attribute itself.
    let keyword_defaults = args.kwonlyargs.iter().any(|arg| arg.default.is_some());
    if !bindings.bound_once(&owner.name)
        || bindings.assigns_dunder()
        || (keyword_defaults && mentions_reflection(source))
        || std::iter::once(&module_owner.foreign_writes)
            .chain(earlier)
            .any(|foreign| {
                foreign.names_may_differ_elsewhere()
                    || foreign.may_replace_reader_code()
                    || (keyword_defaults && foreign.reflection_elsewhere())
                    || foreign.may_rebind(&owner.name, &owner.file)
                    || builtins
                        .iter()
                        .any(|name| foreign.may_rebind(name, &owner.file))
            })
        || !builtins.iter().all(|name| bindings.unbound(name))
        || args
            .vararg
            .iter()
            .chain(&args.kwarg)
            .any(|arg| builtins.contains(&arg.arg.as_str()))
    {
        return None;
    }
    Some(())
}

pub(in super::super) struct AddedFlag {
    length: LengthTest,
    pub(in super::super) flag: String,
    operation: ast::BoolOp,
    negated: bool,
}

impl AddedFlag {
    pub(in super::super) fn read(
        old: &str,
        new: &str,
        (owner, owners): (&PythonOwner, &[PythonOwner]),
        source: &str,
    ) -> Option<Self> {
        if !old.contains("len")
            || !new.contains("len")
            || !(new.contains("and") || new.contains("or"))
            || old.len().max(new.len()) > 8192
        {
            return None;
        }
        // Compare the syntax nodes' spans. A simultaneous change to the bound,
        // sequence, comparison or wrapper needs its own evidence.
        let text = format!("{old}\n{new}\n");
        let Mod::Module(module) = parse_module_result(&owner.file, &text).ok()? else {
            return None;
        };
        let [Stmt::Expr(before), Stmt::Expr(after)] = module.body.as_slice() else {
            return None;
        };
        let (mut before, mut after) = (before.value.as_ref(), after.value.as_ref());
        let mut negated = false;
        let mut builtins: &[&str] = &["len"];
        loop {
            match (before, after) {
                (Expr::UnaryOp(a), Expr::UnaryOp(b))
                    if a.op == ast::UnaryOp::Not && b.op == a.op =>
                {
                    (before, after) = (&a.operand, &b.operand);
                    negated = !negated;
                }
                (Expr::Call(a), Expr::Call(b)) => {
                    (before, after) = (bool_argument(a)?, bool_argument(b)?);
                    builtins = &["len", "bool"];
                }
                _ => break,
            }
        }
        // The comparison is unchanged. Equality and inequality can also
        // mask a flag, so use every comparison LengthTest::holds can read.
        let length = LengthTest::read(before)?;
        let Expr::BoolOp(chain) = after else {
            return None;
        };
        let (comparison, flag) = match chain.values.as_slice() {
            [other, Expr::Name(flag)] | [Expr::Name(flag), other] => (other, flag.id.as_str()),
            _ => return None,
        };
        let spelling = |expr: &Expr| text.get(usize::from(expr.start())..usize::from(expr.end()));
        let parameter = |name: &str| owner.parameters.iter().any(|p| p.name == name);
        if spelling(before)? != spelling(comparison)?
            || !parameter(&length.name)
            || !parameter(flag)
            || length.name == flag
        {
            return None;
        }
        intact_bindings((owner, owners), source, builtins, None)?;
        Some(Self {
            length,
            flag: flag.to_string(),
            operation: chain.op,
            negated,
        })
    }

    pub(in super::super) fn branches(&self, row: &CallRow) -> Option<(bool, bool)> {
        let before = self
            .length
            .holds(row_length(row, &self.length.name, None)?)?;
        let flag = match row.bindings.get(&self.flag)?.value.as_str() {
            "True" => true,
            "False" => false,
            _ => return None,
        };
        let after = match self.operation {
            ast::BoolOp::And => before && flag,
            ast::BoolOp::Or => before || flag,
        };
        Some((before ^ self.negated, after ^ self.negated))
    }

    /// Show the two values together, even when the function supplies the
    /// flag's default. A list display has a length but no scalar binding.
    pub(in super::super) fn inputs(&self, row: &CallRow) -> Option<[ValueFact; 2]> {
        let length = row_length(row, &self.length.name, None)?;
        let flag = &row.bindings.get(&self.flag)?.value;
        Some(
            [
                format!("len({}) = {length}", self.length.name),
                format!("{} = {flag}", self.flag),
            ]
            .map(|value| ValueFact {
                file: Some(row.file.clone()),
                line: row.line,
                text: row.text.clone(),
                value,
                context: ValueContext::FunctionArgument,
            }),
        )
    }
}

fn bool_argument(call: &ast::ExprCall) -> Option<&Expr> {
    match (call.func.as_ref(), call.args.as_slice()) {
        (Expr::Name(name), [argument])
            if name.id.as_str() == "bool" && call.keywords.is_empty() =>
        {
            Some(argument)
        }
        _ => None,
    }
}
