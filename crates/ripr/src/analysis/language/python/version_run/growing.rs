//! Lists and dicts a function builds up (`found = []`, `found.append(x)`).
//!
//! A [`Value`] is copied, not shared, so changing one in place is only right
//! when nothing else holds the same object. [`grown_names`] finds the locals
//! that own what they hold: each one is only ever bound to a new list or dict,
//! and is never stored, passed on or given a second name before the function
//! returns it.

use super::{
    BTreeSet, Expr, Locals, MAX_SIZE, ModuleBindingFacts, Names, Run, Stmt, Value, ast, builtins,
    entry,
};
use super::{letters, walk_expr};

/// Built-ins whose result holds nothing of a list or dict passed to them.
const PLAIN_RESULT: &[&str] = &[
    "len",
    "str",
    "bool",
    "int",
    "float",
    "abs",
    "round",
    "any",
    "all",
    "isinstance",
    "range",
];
/// Built-ins that give a new list or tuple of their argument's items.
const NEW_RESULT: &[&str] = &["list", "tuple", "sorted", "reversed", "enumerate", "zip"];

/// The locals of `body` that a statement may change in place.
pub(super) fn grown_names(
    body: &[Stmt],
    parameters: &[&str],
    module: &ModuleBindingFacts,
) -> BTreeSet<String> {
    let mut found = Found::default();
    let own_names = PLAIN_RESULT
        .iter()
        .chain(NEW_RESULT)
        .chain(&["dict"])
        .all(|name| module.unbound(name));
    if !own_names || found.block(body).is_none() {
        return BTreeSet::new();
    }
    found
        .owned
        .into_iter()
        .filter(|name| !found.shared.contains(name) && !parameters.contains(&name.as_str()))
        .collect()
}

#[derive(Default)]
struct Found {
    /// Names bound to a new list or dict.
    owned: BTreeSet<String>,
    /// Names bound to anything else, or whose object something else may hold.
    shared: BTreeSet<String>,
}

impl Found {
    /// `None` when a statement is not one the run reads.
    fn block(&mut self, body: &[Stmt]) -> Option<()> {
        for statement in body {
            match statement {
                // Nothing runs after these.
                Stmt::Return(_) | Stmt::Raise(_) => {}
                Stmt::Assign(assign) => match assign.targets.as_slice() {
                    [target] => self.bound(target, &assign.value),
                    // `a = b = []` is one list.
                    targets => {
                        targets.iter().for_each(|target| self.share(target));
                        self.kept(&assign.value);
                    }
                },
                Stmt::AnnAssign(assign) => {
                    if let Some(value) = &assign.value {
                        self.bound(&assign.target, value);
                    }
                }
                Stmt::AugAssign(assign) => {
                    if let Expr::Subscript(place) = assign.target.as_ref() {
                        self.place(place);
                        self.kept(&assign.value);
                    } else {
                        // `a += b` takes the items of `b`.
                        self.read(&assign.value);
                    }
                }
                Stmt::If(branch) => {
                    self.passing(&branch.test);
                    self.block(&branch.body)?;
                    self.block(&branch.orelse)?;
                }
                Stmt::While(looped) => {
                    self.passing(&looped.test);
                    self.block(&looped.body)?;
                    self.block(&looped.orelse)?;
                }
                Stmt::For(each) => {
                    self.share(&each.target);
                    self.read(&each.iter);
                    self.block(&each.body)?;
                    self.block(&each.orelse)?;
                }
                Stmt::Expr(expression) => match grown_by(&expression.value) {
                    Some((_, "extend", [items])) => self.read(items),
                    Some((_, _, arguments)) => {
                        arguments.iter().for_each(|argument| self.kept(argument));
                    }
                    None => self.kept(&expression.value),
                },
                Stmt::Pass(_) | Stmt::Break(_) | Stmt::Continue(_) => {}
                _ => return None,
            }
        }
        Some(())
    }

    fn bound(&mut self, target: &Expr, value: &Expr) {
        match (target, value) {
            (Expr::Name(name), value) if is_new(value) => {
                self.owned.insert(name.id.to_string());
                self.kept(value);
            }
            (Expr::Tuple(targets), Expr::Tuple(values))
                if targets.elts.len() == values.elts.len() =>
            {
                for (target, value) in targets.elts.iter().zip(&values.elts) {
                    self.bound(target, value);
                }
            }
            (Expr::Subscript(place), value) => {
                self.place(place);
                self.kept(value);
            }
            (target, value) => {
                self.share(target);
                self.kept(value);
            }
        }
    }

    /// `held[key] = ...`
    fn place(&mut self, place: &ast::ExprSubscript) {
        if !matches!(place.value.as_ref(), Expr::Name(_)) {
            self.share(&place.value);
        }
        self.kept(&place.slice);
    }

    /// Every name in `expression` is out of reach.
    fn share(&mut self, expression: &Expr) {
        walk_expr(expression, &mut |part| {
            if let Expr::Name(name) = part {
                self.shared.insert(name.id.to_string());
            }
        });
    }

    /// Only the items of `expression`'s value are kept.
    fn read(&mut self, expression: &Expr) {
        if !matches!(expression, Expr::Name(_)) {
            self.kept(expression);
        }
    }

    /// The value of `expression` is looked at and dropped.
    fn passing(&mut self, expression: &Expr) {
        match expression {
            Expr::Name(_) | Expr::Constant(_) => {}
            Expr::BoolOp(each) => each.values.iter().for_each(|value| self.passing(value)),
            Expr::UnaryOp(each) => self.passing(&each.operand),
            Expr::Compare(each) => {
                self.passing(&each.left);
                each.comparators.iter().for_each(|side| self.passing(side));
            }
            other => self.kept(other),
        }
    }

    /// The value of `expression` may be stored.
    fn kept(&mut self, expression: &Expr) {
        match expression {
            Expr::Constant(_) => {}
            Expr::Compare(_) | Expr::UnaryOp(_) => self.passing(expression),
            Expr::BinOp(each) => {
                self.read(&each.left);
                self.read(&each.right);
            }
            Expr::BoolOp(each) => each.values.iter().for_each(|value| self.kept(value)),
            Expr::IfExp(each) => {
                self.passing(&each.test);
                self.kept(&each.body);
                self.kept(&each.orelse);
            }
            Expr::Subscript(each) => {
                self.read(&each.value);
                self.kept(&each.slice);
            }
            Expr::Slice(each) => [&each.lower, &each.upper, &each.step]
                .into_iter()
                .flatten()
                .for_each(|bound| self.kept(bound)),
            Expr::List(each) => each.elts.iter().for_each(|item| self.kept(item)),
            Expr::Tuple(each) => each.elts.iter().for_each(|item| self.kept(item)),
            Expr::JoinedStr(each) => each.values.iter().for_each(|part| self.kept(part)),
            Expr::FormattedValue(each) => self.passing(&each.value),
            Expr::ListComp(each) => self.comprehension(&each.elt, &each.generators),
            Expr::GeneratorExp(each) => self.comprehension(&each.elt, &each.generators),
            Expr::Call(call) if call.keywords.is_empty() => match call.func.as_ref() {
                Expr::Name(name) if PLAIN_RESULT.contains(&name.id.as_str()) => {
                    call.args.iter().for_each(|argument| self.passing(argument));
                }
                Expr::Name(name) if NEW_RESULT.contains(&name.id.as_str()) => {
                    call.args.iter().for_each(|argument| self.read(argument));
                }
                Expr::Attribute(method) => {
                    self.read(&method.value);
                    let joined = method.attr.as_str() == "join";
                    for argument in &call.args {
                        if joined {
                            self.read(argument);
                        } else {
                            self.kept(argument);
                        }
                    }
                }
                _ => self.share(expression),
            },
            other => self.share(other),
        }
    }

    fn comprehension(&mut self, of: &Expr, generators: &[ast::Comprehension]) {
        self.kept(of);
        for each in generators {
            self.read(&each.iter);
            each.ifs.iter().for_each(|test| self.passing(test));
        }
    }
}

/// Whether `value` is a list or dict nothing else holds, if it is one at all.
fn is_new(value: &Expr) -> bool {
    match value {
        Expr::List(_) | Expr::Dict(_) | Expr::ListComp(_) | Expr::BinOp(_) => true,
        Expr::Call(call) => match call.func.as_ref() {
            Expr::Name(name) => matches!(name.id.as_str(), "list" | "sorted" | "dict"),
            Expr::Attribute(method) => method.attr.as_str() == "split",
            _ => false,
        },
        _ => false,
    }
}

/// Whether the statement's value is taken out of a list by `pop`.
pub(super) fn pops(expression: &Expr) -> bool {
    matches!(grown_by(expression), Some((_, "pop", _)))
}

/// The local, the method and the arguments of `found.append(x)`.
fn grown_by(expression: &Expr) -> Option<(&str, &str, &[Expr])> {
    let Expr::Call(call) = expression else {
        return None;
    };
    let Expr::Attribute(method) = call.func.as_ref() else {
        return None;
    };
    let Expr::Name(name) = method.value.as_ref() else {
        return None;
    };
    call.keywords
        .is_empty()
        .then_some((name.id.as_str(), method.attr.as_str(), &call.args))
}

impl Run<'_, '_> {
    /// `found.append(x)` and the like as a statement.
    pub(super) fn grow(
        &mut self,
        expression: &Expr,
        names: &mut Names,
        locals: &Locals,
    ) -> Option<()> {
        let (name, method, arguments) = grown_by(expression)?;
        let given = match (method, arguments) {
            ("append", [item]) => vec![self.local_value(item, names, locals)?],
            ("extend", [items]) => match self.walked_value(items, names, locals)? {
                Value::List(items) | Value::Tuple(items) => items,
                Value::Str(text) => letters(&text),
                _ => return None,
            },
            ("pop", _) => return self.pop(expression, names, locals).map(|_| ()),
            ("sort", []) => {
                let held = self.own(name, names, locals)?.clone();
                let sorted = builtins::function("sorted", &[held])?;
                *self.own(name, names, locals)? = sorted;
                return Some(());
            }
            ("reverse", []) => {
                let Value::List(items) = self.own(name, names, locals)? else {
                    return None;
                };
                items.reverse();
                return Some(());
            }
            _ => return None,
        };
        let Value::List(items) = self.own(name, names, locals)? else {
            return None;
        };
        items.extend(given);
        (items.len() <= MAX_SIZE).then_some(())
    }

    /// `found.pop()` or `found.pop(at)`: the item it takes out.
    pub(super) fn pop(
        &mut self,
        expression: &Expr,
        names: &mut Names,
        locals: &Locals,
    ) -> Option<Value> {
        let (name, "pop", arguments) = grown_by(expression)? else {
            return None;
        };
        let at = match arguments {
            [] => -1,
            [at] => match self.local_value(at, names, locals)? {
                Value::Int(at) => at,
                _ => return None,
            },
            _ => return None,
        };
        let Value::List(items) = self.own(name, names, locals)? else {
            return None;
        };
        let length = i128::try_from(items.len()).ok()?;
        let at = usize::try_from(if at < 0 { at + length } else { at }).ok()?;
        (at < items.len()).then(|| items.remove(at))
    }

    /// `found += items` for a list `found`.
    pub(super) fn grow_by(
        &mut self,
        name: &str,
        more: Value,
        names: &mut Names,
        locals: &Locals,
    ) -> Option<()> {
        let Value::List(items) = self.own(name, names, locals)? else {
            return None;
        };
        match more {
            Value::List(more) | Value::Tuple(more) => items.extend(more),
            Value::Str(text) => items.extend(letters(&text)),
            _ => return None,
        }
        (items.len() <= MAX_SIZE).then_some(())
    }

    /// `held[key] = value`, or `held[key] <op>= value`.
    pub(super) fn store(
        &mut self,
        place: &ast::ExprSubscript,
        op: Option<&ast::Operator>,
        value: &Expr,
        names: &mut Names,
        locals: &Locals,
    ) -> Option<()> {
        let Expr::Name(name) = place.value.as_ref() else {
            return None;
        };
        let name = name.id.as_str();
        // Python reads the value first, but the old item before it for `+=`.
        // Neither changes anything here, so the order does not show.
        let mut value = self.local_value(value, names, locals)?;
        let key = self.local_value(&place.slice, names, locals)?;
        if let Some(op) = op {
            let held = self.local_value(&Expr::Subscript(place.clone()), names, locals)?;
            if matches!(held, Value::List(_) | Value::Dict(_)) {
                return None;
            }
            value = builtins::arithmetic(op, held, value)?;
        }
        match self.own(name, names, locals)? {
            Value::List(items) => {
                let Value::Int(at) = key else { return None };
                let length = i128::try_from(items.len()).ok()?;
                let at = if at < 0 { at + length } else { at };
                *items.get_mut(usize::try_from(at).ok()?)? = value;
            }
            Value::Dict(entries) => {
                if matches!(key, Value::List(_) | Value::Dict(_) | Value::Tuple(_)) {
                    return None;
                }
                if entry(entries, &key)?.is_some() {
                    let (_, held) = entries
                        .iter_mut()
                        .find(|(known, _)| known.equals(&key) == Some(true))?;
                    *held = value;
                } else {
                    entries.push((key, value));
                }
                if entries.len() > MAX_SIZE {
                    return None;
                }
            }
            _ => return None,
        }
        Some(())
    }

    /// The object of a local that may change in place now: a loop over it is
    /// not running.
    fn own<'n>(&self, name: &str, names: &'n mut Names, locals: &Locals) -> Option<&'n mut Value> {
        if !locals.grown.contains(name) || self.walked.iter().any(|walked| walked == name) {
            return None;
        }
        names.get_mut(name)
    }
}
