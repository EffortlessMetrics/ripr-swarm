//! Lists and dicts a function builds up (`found = []`, `found.append(x)`).
//!
//! A [`Value`] is copied, not shared, so changing one in place is only right
//! when nothing else holds the same object. [`grown_names`] finds the locals
//! that own what they hold: each one is only ever bound to a new list or dict,
//! and is never stored, passed on or given a second name before the function
//! returns it.

use super::super::module_constants::visit_statements;
use super::{
    BTreeSet, Expr, Locals, MAX_SIZE, ModuleBindingFacts, Names, Run, Stmt, Value, ast, builtins,
    entry,
};
use super::{gathered, letters, walk_expr};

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
const NEW_RESULT: &[&str] = &[
    "list",
    "tuple",
    "set",
    "sorted",
    "reversed",
    "enumerate",
    "zip",
];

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
                Stmt::Assert(assert) => self.passing(&assert.test),
                Stmt::Try(tried) => {
                    for body in [&tried.body, &tried.orelse, &tried.finalbody] {
                        self.block(body)?;
                    }
                    for handler in &tried.handlers {
                        let ast::ExceptHandler::ExceptHandler(handler) = handler;
                        self.block(&handler.body)?;
                    }
                    // `finally` runs after a `return` has its value.
                    if !tried.finalbody.is_empty() {
                        self.returned(tried);
                    }
                }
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

    /// Shares what the `return` statements in `tried` give out.
    fn returned(&mut self, tried: &ast::StmtTry) {
        let mut returned = Vec::new();
        visit_statements(&[Stmt::Try(tried.clone())], &mut |statement| {
            if let Stmt::Return(ast::StmtReturn {
                value: Some(value), ..
            }) = statement
            {
                returned.push(value.as_ref().clone());
            }
        });
        returned.iter().for_each(|value| self.share(value));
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
            Expr::SetComp(each) => self.comprehension(&each.elt, &each.generators),
            Expr::DictComp(each) => {
                self.kept(&each.key);
                self.comprehension(&each.value, &each.generators);
            }
            Expr::Set(each) => each.elts.iter().for_each(|item| self.kept(item)),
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
        Expr::List(_)
        | Expr::Dict(_)
        | Expr::Set(_)
        | Expr::ListComp(_)
        | Expr::SetComp(_)
        | Expr::DictComp(_)
        | Expr::BinOp(_) => true,
        Expr::Call(call) => match call.func.as_ref() {
            Expr::Name(name) => matches!(name.id.as_str(), "list" | "sorted" | "dict" | "set"),
            Expr::Attribute(method) => method.attr.as_str() == "split",
            _ => false,
        },
        _ => false,
    }
}

/// Whether the statement may change a local in place, as `found.append(x)` does.
pub(super) fn is_method_call(expression: &Expr) -> bool {
    matches!(expression, Expr::Call(call) if matches!(call.func.as_ref(), Expr::Attribute(_)))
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
        if matches!(
            method,
            "add" | "discard" | "update" | "clear" | "setdefault"
        ) {
            return self.gather(name, method, arguments, names, locals);
        }
        let given = match (method, arguments) {
            ("append", [item]) => vec![self.local_value(item, names, locals)?],
            ("extend", [items]) => match self.walked_value(items, names, locals)? {
                Value::List(items) | Value::Tuple(items) => items,
                Value::Str(text) => letters(&text),
                _ => return None,
            },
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

    /// `seen.add(x)`, `held.update(more)` and the like for a set or a dict.
    fn gather(
        &mut self,
        name: &str,
        method: &str,
        arguments: &[Expr],
        names: &mut Names,
        locals: &Locals,
    ) -> Option<()> {
        let mut given = Vec::new();
        for argument in arguments {
            given.push(self.local_value(argument, names, locals)?);
        }
        let mut given = given.into_iter();
        let given = (given.next(), given.next(), given.next());
        let size = match (self.own(name, names, locals)?, method, given) {
            (Value::Set(items), "add", (Some(item), None, None)) => {
                gathered::add(items, item)?;
                items.len()
            }
            (Value::Set(items), "discard", (Some(item), None, None)) => {
                if item.holds_container() {
                    return None;
                }
                let mut left = Vec::new();
                for held in items.iter() {
                    if !held.equals(&item)? {
                        left.push(held.clone());
                    }
                }
                *items = left;
                0
            }
            (Value::Set(items), "clear", (None, ..)) => {
                items.clear();
                0
            }
            (Value::Dict(entries), "clear", (None, ..)) => {
                entries.clear();
                0
            }
            (
                Value::Set(items),
                "update",
                (Some(Value::Set(more) | Value::List(more) | Value::Tuple(more)), None, None),
            ) => {
                for item in more {
                    gathered::add(items, item)?;
                }
                items.len()
            }
            (Value::Dict(entries), "update", (Some(Value::Dict(more)), None, None)) => {
                gathered::merge(entries, more)?;
                entries.len()
            }
            (Value::Dict(entries), "setdefault", (Some(key), Some(value), None)) => {
                if entry(entries, &key)?.is_none() {
                    gathered::put(entries, key, value)?;
                }
                entries.len()
            }
            _ => return None,
        };
        (size <= MAX_SIZE).then_some(())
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
            if held.holds_container() {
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
                if matches!(key, Value::Tuple(_)) {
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
