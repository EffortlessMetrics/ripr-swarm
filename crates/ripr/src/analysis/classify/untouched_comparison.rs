//! An equality that never sees the changed write (#20707, #20713,
//! RIPR-SPEC-0094 Part C). A whole-object equality confirms any changed side
//! effect by its kind alone, and a brace in a string is enough for that kind,
//! so `assert_eq!(s.name(), "{buf}")` and `assert_eq!("Other(3)",
//! format!("{:?}", o))` read as noticing a write they cannot show.
//!
//! The credit is withheld only when both compared values are read whole:
//! every value they are built from is followed through the straight-line
//! statements of the test and the one-expression functions they call, back
//! to literals, and the changed write reaches none of them. One step that is
//! not read (a method of an unknown type, a `Deref`, an index, a loop) leaves
//! the assertion as it was.

use super::activation::function_parameters;
use super::owner_value_sink::{macro_arguments, parse_expression};
use super::reveal::{assertion_comparison_operands, contains_as_whole_word};
use crate::analysis::facts::{FunctionContainer, FunctionSummary, OracleFact, TestSummary};
use crate::analysis::rust_index::RustIndex;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use crate::domain::Probe;
use ra_ap_syntax::ast::{self, HasArgList, HasGenericArgs, HasName};
use ra_ap_syntax::{AstNode, SyntaxNode};
use std::collections::BTreeMap;

const DEPTH_LIMIT: usize = 8;
/// Types that hold no user code: rendering, comparing or dropping one runs
/// nothing of the workspace.
const PLAIN_TYPES: &[&str] = &[
    "String", "Vec", "Option", "bool", "char", "f32", "f64", "i8", "i16", "i32", "i64", "i128",
    "isize", "static", "str", "u8", "u16", "u32", "u64", "u128", "usize",
];
/// The type of a plain value whose own type the code does not spell.
const SOME_PLAIN: &str = "str";
/// The type of a value whose method picks it (`"7".parse()`).
const INFERRED: &str = "?";
const INFERRED_RESULTS: &[&str] = &[
    "collect", "into", "parse", "product", "sum", "try_into", "map", "and_then", "fold",
];

/// A value the reader followed.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Value {
    ty: String,
    written: Written,
}

/// Which part of a value the changed write reaches.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Written {
    Nothing,
    /// The one field the owner's changed statement writes.
    Field,
    Whole,
}

impl Value {
    fn untouched(ty: &str) -> Self {
        Self {
            ty: ty.to_string(),
            written: Written::Nothing,
        }
    }

    fn is_untouched(&self) -> bool {
        self.written == Written::Nothing
    }
}

type Bindings = BTreeMap<String, Value>;

/// The changed write and the code its value is followed through.
pub(in crate::analysis) struct ChangedWrite<'a> {
    pub(in crate::analysis) probe: &'a Probe,
    pub(in crate::analysis) owner: &'a FunctionSummary,
    pub(in crate::analysis) index: &'a RustIndex,
    /// The one field of `self` the changed statement writes, when no other
    /// state of the object depends on it.
    pub(in crate::analysis) field: Option<&'a str>,
}

impl ChangedWrite<'_> {
    /// Whether both sides of `assertion` are read whole and the write reaches
    /// neither.
    pub(in crate::analysis) fn is_absent_from(
        &self,
        test: &TestSummary,
        assertion: &OracleFact,
    ) -> bool {
        let read = || {
            let bindings = self.bindings_at(test, assertion)?;
            assertion_comparison_operands(&assertion.text)?
                .into_iter()
                .all(|operand| {
                    parse_expression(operand)
                        .and_then(|operand| self.value(&operand, &bindings, 0))
                        .is_some_and(|value| {
                            value.is_untouched()
                                && (is_plain(&value.ty) || self.is_derived(&value.ty, "eq", 0))
                        })
                })
                .then_some(())
        };
        read().is_some()
    }

    /// The bindings the reader followed up to the statement `assertion`.
    fn bindings_at(&self, test: &TestSummary, assertion: &OracleFact) -> Option<Bindings> {
        let source = test.body.as_str();
        let text = assertion.text.trim().trim_end_matches(';').trim_end();
        let (at, _) = source.match_indices(text).find(|(at, _)| {
            test.start_line + source[..*at].matches('\n').count() == assertion.line
        })?;
        let parse = parse_clean_source_file_memoized(source)?;
        let function = parse.tree().syntax().children().find_map(ast::Fn::cast)?;
        let body = function.body()?.stmt_list()?;
        let mut bindings = Bindings::new();
        for statement in body.statements() {
            if usize::from(statement.syntax().text_range().end()) > at {
                return (usize::from(statement.syntax().text_range().start()) == at)
                    .then_some(bindings);
            }
            self.run(&statement, &mut bindings)?;
        }
        let tail = body.tail_expr()?;
        (usize::from(tail.syntax().text_range().start()) == at).then_some(bindings)
    }

    fn run(&self, statement: &ast::Stmt, bindings: &mut Bindings) -> Option<()> {
        match statement {
            ast::Stmt::Item(item) => matches!(item, ast::Item::Use(_)).then_some(()),
            ast::Stmt::ExprStmt(statement) => {
                self.apply(&statement.expr()?, bindings);
                Some(())
            }
            ast::Stmt::LetStmt(binding) => {
                let mut value = None;
                if let Some(initializer) = binding.initializer() {
                    value = self.value(&initializer, bindings, 0);
                    self.apply(&initializer, bindings);
                }
                if let Some(ty) = binding.ty() {
                    let ty = ty.syntax().text().to_string();
                    value = value.and_then(|value| typed(value, &ty));
                }
                let pattern = binding.pat()?;
                for name in pattern
                    .syntax()
                    .descendants()
                    .filter_map(ast::IdentPat::cast)
                    .filter_map(|bound| bound.name())
                {
                    bindings.remove(name.text().trim());
                }
                if let (ast::Pat::IdentPat(bound), Some(value)) = (&pattern, value)
                    && bound.pat().is_none()
                    && bound.ref_token().is_none()
                {
                    bindings.insert(bound.name()?.text().to_string(), value);
                }
                Some(())
            }
        }
    }

    /// What running `expr` does to the followed bindings. A binding used in a
    /// way that is not read is no longer followed.
    fn apply(&self, expr: &ast::Expr, bindings: &mut Bindings) {
        let before = bindings.clone();
        for (name, value) in &before {
            match self.after(expr, name, value, &before) {
                Some(value) => bindings.insert(name.clone(), value),
                None => bindings.remove(name),
            };
        }
    }

    /// The value of the local `name` after `expr` ran, when that is read.
    fn after(
        &self,
        expr: &ast::Expr,
        name: &str,
        value: &Value,
        bindings: &Bindings,
    ) -> Option<Value> {
        let mut value = value.clone();
        if shadows(expr, name) {
            return Some(value);
        }
        for node in expr.syntax().descendants() {
            if let Some(call) = ast::MacroCall::cast(node.clone()) {
                if !contains_as_whole_word(&call.syntax().text().to_string(), name) {
                    continue;
                }
                if !matches!(
                    last_name(call.path()).as_deref(),
                    Some("assert" | "assert_eq" | "assert_ne" | "format" | "println" | "vec")
                ) {
                    return None;
                }
                for argument in macro_arguments(&call)? {
                    if contains_as_whole_word(&argument, name) {
                        let argument = argument
                            .strip_prefix(&format!("{name} = "))
                            .unwrap_or(&argument);
                        value = self.after(&parse_expression(argument)?, name, &value, bindings)?;
                    }
                }
                continue;
            }
            let Some(place) = ast::PathExpr::cast(node) else {
                continue;
            };
            if place.syntax().text() != name {
                continue;
            }
            if place
                .syntax()
                .ancestors()
                .take_while(|node| node != expr.syntax())
                .chain([expr.syntax().clone()])
                .any(|node| is_conditional(&node))
            {
                return None;
            }
            value = self.used(place.syntax(), expr.syntax(), &value, bindings)?;
        }
        Some(value)
    }

    /// The value of the local at `place` after the one use of it there.
    fn used(
        &self,
        place: &SyntaxNode,
        whole: &SyntaxNode,
        value: &Value,
        bindings: &Bindings,
    ) -> Option<Value> {
        let plain = is_plain(&value.ty);
        // Reading a value of these types changes nothing in it.
        let read = || (plain || self.is_derived(&value.ty, "", 0)).then(|| value.clone());
        if place == whole {
            return read();
        }
        let parent = place.parent()?;
        if let Some(call) = ast::MethodCallExpr::cast(parent.clone()) {
            let method = call.name_ref()?.text().to_string();
            if plain && leaks_a_borrow(&method) {
                return None;
            }
            if plain && empties(&call, &method) {
                return Some(Value::untouched(&value.ty));
            }
            if plain && value.written == Written::Whole {
                return Some(value.clone());
            }
            if method == self.owner.name && !plain {
                // The owner writes its one field of this object.
                let is_owner_type = self.owner.item.has_self_param
                    && self_type(self.owner) == Some(value.ty.as_str())
                    && self.named(&method, None).count() == 1;
                return (is_owner_type && self.field.is_some()).then(|| Value {
                    ty: value.ty.clone(),
                    written: Written::Field,
                });
            }
            if matches!(method.as_str(), "clone" | "to_string") {
                return read();
            }
            let receiver = ast::Expr::cast(place.clone())?;
            let reads = |argument| self.untouched(&argument, bindings, 0).is_some();
            return if plain {
                call.arg_list()?.args().all(reads).then(|| value.clone())
            } else {
                // A method whose one expression is read has no other effect.
                let only = Bindings::from([(receiver.syntax().text().to_string(), value.clone())]);
                self.value(&ast::Expr::MethodCallExpr(call), &only, 0)
                    .map(|_| value.clone())
            };
        }
        if let Some(assignment) = ast::BinExpr::cast(parent.clone())
            && let Some(ast::BinaryOp::Assignment { op }) = assignment.op_kind()
        {
            if assignment.lhs()?.syntax() != place {
                return read();
            }
            let stored = self.untouched(&assignment.rhs()?, bindings, 0);
            return match op {
                None => stored,
                Some(_) => stored.filter(|_| plain).map(|_| value.clone()),
            };
        }
        if let Some(borrow) = ast::RefExpr::cast(parent.clone()) {
            if borrow.mut_token().is_none() {
                return read();
            }
            let (call, position) = argument_of(borrow.syntax())?;
            // `std::mem::take(&mut s)`, unless the workspace has its own `take`.
            if plain
                && last_word(&call) == "take"
                && position == 0
                && self.named("take", None).next().is_none()
            {
                return Some(Value::untouched(&value.ty));
            }
            if self.leaves_argument(&call, position, 0) {
                return Some(value.clone());
            }
            return plain.then(|| Value {
                ty: value.ty.clone(),
                written: Written::Whole,
            });
        }
        if ast::FieldExpr::can_cast(parent.kind()) {
            let user = parent.parent()?;
            let is_only_read = ast::ExprStmt::can_cast(user.kind())
                || ast::ArgList::can_cast(user.kind())
                || ast::LetStmt::can_cast(user.kind());
            return (&parent == whole || is_only_read).then(read)?;
        }
        (ast::ArgList::can_cast(parent.kind())
            || ast::ParenExpr::can_cast(parent.kind())
            || ast::RecordExprField::can_cast(parent.kind())
            || ast::TupleExpr::can_cast(parent.kind()))
        .then(read)?
    }

    /// Whether every function `call` may run is read and none of them writes
    /// a value that depends on the change through its argument at `position`.
    fn leaves_argument(&self, call: &SyntaxNode, position: usize, depth: usize) -> bool {
        let (name, qualifier, is_method) = match ast::MethodCallExpr::cast(call.clone()) {
            Some(call) => match call.name_ref() {
                Some(name) => (name.text().to_string(), None, true),
                None => return false,
            },
            None => match callee(call) {
                Some((name, qualifier)) => (name, qualifier, false),
                None => return false,
            },
        };
        let mut functions = self
            .named(&name, qualifier.as_deref())
            .filter(|function| !is_method || function.item.has_self_param)
            .peekable();
        depth < DEPTH_LIMIT
            && functions.peek().is_some()
            && functions.all(|function| {
                // `Log::put(&mut log, &mut s)` writes the receiver out.
                let receiver = usize::from(!is_method && function.item.has_self_param);
                position
                    .checked_sub(receiver)
                    .and_then(|at| function_parameters(function).get(at).cloned())
                    .is_some_and(|parameter| self.leaves_parameter(function, &parameter, depth))
            })
    }

    fn leaves_parameter(&self, function: &FunctionSummary, parameter: &str, depth: usize) -> bool {
        let is_written_by_the_change = |changed: &str| {
            contains_as_whole_word(changed, parameter)
                || changed.contains(['?', '{'])
                || ["return", "break", "continue"]
                    .iter()
                    .any(|word| contains_as_whole_word(changed, word))
        };
        if self.is_owner(function)
            && (is_written_by_the_change(&self.probe.expression)
                || self
                    .probe
                    .before
                    .as_deref()
                    .is_some_and(is_written_by_the_change))
        {
            return false;
        }
        let read = || {
            let parse = parse_clean_source_file_memoized(function.body.as_str())?;
            let item = parse.tree().syntax().children().find_map(ast::Fn::cast)?;
            let body = item.body()?;
            let written = item.param_list()?.params().find_map(|declared| {
                let name = match declared.pat()? {
                    ast::Pat::IdentPat(bound) => bound.name()?.text().to_string(),
                    _ => return None,
                };
                (name == parameter).then_some(declared.ty()?)
            })?;
            let ast::Type::RefType(written) = written else {
                return None;
            };
            if !is_plain(&written.ty()?.syntax().text().to_string()) {
                return None;
            }
            for node in body.syntax().descendants().skip(1) {
                if is_conditional(&node) || ast::TryExpr::can_cast(node.kind()) {
                    return None;
                }
                if let Some(call) = ast::MacroCall::cast(node.clone())
                    && contains_as_whole_word(&call.syntax().text().to_string(), parameter)
                {
                    return None;
                }
                let is_place = ast::PathExpr::can_cast(node.kind()) && node.text() == parameter;
                if is_place {
                    self.leaves_place(&node, depth)?;
                }
            }
            Some(())
        };
        read().is_some()
    }

    /// `out.push_str("ok")` and a call that leaves its argument in turn.
    fn leaves_place(&self, place: &SyntaxNode, depth: usize) -> Option<()> {
        if let Some(call) = ast::MethodCallExpr::cast(place.parent()?) {
            return (!leaks_a_borrow(call.name_ref()?.text().trim())
                && call
                    .arg_list()?
                    .args()
                    .all(|argument| self.untouched(&argument, &Bindings::new(), 0).is_some()))
            .then_some(());
        }
        let argument = place
            .ancestors()
            .take_while(|node| !ast::ArgList::can_cast(node.kind()))
            .last()?;
        let (call, position) = argument_of(&argument)?;
        self.leaves_argument(&call, position, depth + 1)
            .then_some(())
    }

    fn untouched(&self, expr: &ast::Expr, bindings: &Bindings, depth: usize) -> Option<Value> {
        self.value(expr, bindings, depth)
            .filter(Value::is_untouched)
    }

    fn untouched_plain(
        &self,
        expr: &ast::Expr,
        bindings: &Bindings,
        depth: usize,
    ) -> Option<Value> {
        self.untouched(expr, bindings, depth)
            .filter(|value| is_plain(&value.ty))
    }

    /// The value of `expr`, when every step to it is read.
    fn value(&self, expr: &ast::Expr, bindings: &Bindings, depth: usize) -> Option<Value> {
        if depth > DEPTH_LIMIT {
            return None;
        }
        let value = |expr: &ast::Expr| self.value(expr, bindings, depth);
        let all_plain = |mut parts: Box<dyn Iterator<Item = ast::Expr>>, ty: &str| {
            parts
                .all(|part| self.untouched_plain(&part, bindings, depth).is_some())
                .then(|| Value::untouched(ty))
        };
        match expr {
            ast::Expr::Literal(_) => Some(Value::untouched(SOME_PLAIN)),
            ast::Expr::ParenExpr(inner) => value(&inner.expr()?),
            ast::Expr::RefExpr(inner) if inner.mut_token().is_none() => value(&inner.expr()?),
            ast::Expr::BlockExpr(block) => (block.modifier().is_none()
                && block.statements().next().is_none())
            .then(|| value(&block.tail_expr()?))?,
            ast::Expr::PrefixExpr(prefix) => (prefix.op_kind()? != ast::UnaryOp::Deref)
                .then(|| self.untouched_plain(&prefix.expr()?, bindings, depth))?,
            ast::Expr::BinExpr(operation)
                if !matches!(
                    operation.op_kind(),
                    None | Some(ast::BinaryOp::Assignment { .. })
                ) =>
            {
                all_plain(
                    Box::new([operation.lhs()?, operation.rhs()?].into_iter()),
                    SOME_PLAIN,
                )
            }
            ast::Expr::ArrayExpr(array) => all_plain(Box::new(array.exprs()), "Vec"),
            ast::Expr::TupleExpr(tuple) => all_plain(Box::new(tuple.fields()), SOME_PLAIN),
            ast::Expr::PathExpr(path) => {
                let path = path.path()?;
                match path.as_single_name_ref() {
                    Some(name) if bindings.contains_key(name.text().trim()) => {
                        bindings.get(name.text().trim()).cloned()
                    }
                    _ => self.constant(&last_name(Some(path))?, depth),
                }
            }
            ast::Expr::RecordExpr(record) => {
                let fields = record.record_expr_field_list()?;
                if fields.dotdot_token().is_some() {
                    return None;
                }
                let ty = resolved(last_name(record.path())?, bindings);
                let declared = self.fields_of(&ty)?;
                fields
                    .fields()
                    .all(|field| {
                        let stored = || {
                            let name = field.field_name()?.text().to_string();
                            let ty = declared.get(&name)?;
                            typed(self.untouched(&field.expr()?, bindings, depth)?, ty)
                        };
                        stored().is_some()
                    })
                    .then(|| Value::untouched(&ty))
            }
            ast::Expr::FieldExpr(access) => {
                let base = value(&access.expr()?)?;
                let field = access.name_ref()?.text().to_string();
                let is_written = match base.written {
                    Written::Nothing => false,
                    Written::Field => self.field == Some(field.as_str()),
                    Written::Whole => true,
                };
                if is_written {
                    return None;
                }
                let ty = self.fields_of(&base.ty)?.remove(&field)?;
                (is_plain(&ty) || self.fields_of(&ty).is_some()).then(|| Value::untouched(&ty))
            }
            ast::Expr::CallExpr(call) => self.call(call, bindings, depth),
            ast::Expr::MethodCallExpr(call) => self.method(call, bindings, depth),
            ast::Expr::MacroExpr(call) => {
                let call = call.macro_call()?;
                let arguments = macro_arguments(&call)?;
                match last_name(call.path())?.as_str() {
                    "format" => self.renders(&arguments, bindings, depth),
                    "vec" => {
                        let parts = arguments
                            .iter()
                            .map(|argument| parse_expression(argument))
                            .collect::<Option<Vec<_>>>()?;
                        all_plain(Box::new(parts.into_iter()), "Vec")
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// The one constant `name` of the workspace.
    fn constant(&self, name: &str, depth: usize) -> Option<Value> {
        let mut found = self.items::<ast::Const>("const", name);
        let (Some(constant), None) = (found.next(), found.next()) else {
            return None;
        };
        let value = self.untouched(&constant.body()?, &Bindings::new(), depth + 1)?;
        typed(value, &constant.ty()?.syntax().text().to_string())
    }

    fn call(&self, call: &ast::CallExpr, bindings: &Bindings, depth: usize) -> Option<Value> {
        let (name, qualifier) = callee(call.syntax())?;
        let qualifier = qualifier.map(|name| resolved(name, bindings));
        let arguments: Vec<ast::Expr> = call.arg_list()?.args().collect();
        if name.starts_with(char::is_uppercase) {
            let ty = resolved(name, bindings);
            let declared = self.fields_of(&ty)?;
            return (declared.len() == arguments.len()
                && arguments.iter().enumerate().all(|(at, argument)| {
                    self.untouched(argument, bindings, depth)
                        .zip(declared.get(&at.to_string()))
                        .and_then(|(value, ty)| typed(value, ty))
                        .is_some()
                }))
            .then(|| Value::untouched(&ty));
        }
        if let Some(ty @ ("String" | "Vec")) = qualifier.as_deref() {
            return (matches!(name.as_str(), "new" | "from" | "with_capacity" | "default")
                && arguments
                    .iter()
                    .all(|argument| self.untouched_plain(argument, bindings, depth).is_some()))
            .then(|| Value::untouched(ty));
        }
        let mut functions = self.named(&name, qualifier.as_deref());
        match (functions.next(), functions.next()) {
            (Some(function), None) => self.returned(function, None, &arguments, bindings, depth),
            (None, _) if name == "default" && arguments.is_empty() => {
                let ty = qualifier.as_deref()?;
                self.is_derived(ty, "", 0).then(|| Value::untouched(ty))
            }
            _ => None,
        }
    }

    fn method(
        &self,
        call: &ast::MethodCallExpr,
        bindings: &Bindings,
        depth: usize,
    ) -> Option<Value> {
        let receiver = self.value(&call.receiver()?, bindings, depth)?;
        let name = call.name_ref()?.text().to_string();
        let arguments: Vec<ast::Expr> = call.arg_list()?.args().collect();
        if is_plain(&receiver.ty) || receiver.ty == INFERRED {
            // A trait of the workspace may add the method to a plain type.
            let is_std = !leaks_a_borrow(&name)
                && self
                    .named(&name, None)
                    .all(|function| match &function.item.container {
                        FunctionContainer::TraitImpl { self_ty, .. } => {
                            self.fields_of(self_ty).is_some()
                        }
                        FunctionContainer::Trait { .. } | FunctionContainer::Unknown => false,
                        _ => true,
                    });
            let is_read = is_std
                && receiver.is_untouched()
                && call.generic_arg_list().is_none()
                && arguments
                    .iter()
                    .all(|argument| self.untouched_plain(argument, bindings, depth).is_some());
            let is_inferred = receiver.ty == INFERRED || INFERRED_RESULTS.contains(&name.as_str());
            return is_read
                .then(|| Value::untouched(if is_inferred { INFERRED } else { SOME_PLAIN }));
        }
        let mut own = self
            .named(&name, Some(&receiver.ty))
            .filter(|function| function.item.has_self_param);
        match (own.next(), own.next()) {
            (Some(function), None) => self.returned(
                function,
                Some(receiver.clone()),
                &arguments,
                bindings,
                depth,
            ),
            (None, _) if name == "to_string" && arguments.is_empty() => self
                .displays(&receiver, depth)
                .then(|| Value::untouched("String")),
            (None, _) if name == "clone" => self
                .is_derived(&receiver.ty, "", 0)
                .then(|| receiver.clone()),
            _ => None,
        }
    }

    /// What `function` returns, when its body is one expression.
    fn returned(
        &self,
        function: &FunctionSummary,
        receiver: Option<Value>,
        arguments: &[ast::Expr],
        bindings: &Bindings,
        depth: usize,
    ) -> Option<Value> {
        if self.is_owner(function) {
            return None;
        }
        let parse = parse_clean_source_file_memoized(function.body.as_str())?;
        let item = parse.tree().syntax().children().find_map(ast::Fn::cast)?;
        let parameters = function_parameters(function);
        if parameters.len() != arguments.len() || function.item.has_self_param != receiver.is_some()
        {
            return None;
        }
        let mut inner = Bindings::new();
        for (parameter, argument) in parameters.into_iter().zip(arguments) {
            inner.insert(parameter, self.value(argument, bindings, depth)?);
        }
        inner.extend(receiver.map(|value| ("self".to_string(), value)));
        inner.extend(self_type(function).map(|ty| ("Self".to_string(), Value::untouched(ty))));
        let value = self.value(&sole_expression(&item)?, &inner, depth + 1)?;
        let returned = item.ret_type()?.ty()?.syntax().text().to_string();
        if returned == "Self" || !value.is_untouched() {
            return Some(value);
        }
        typed(value, returned.trim_start_matches(['&', ' ']))
    }

    /// The text of `format!(arguments)`, when each value it shows is read.
    fn renders(&self, arguments: &[String], bindings: &Bindings, depth: usize) -> Option<Value> {
        let (format, values) = arguments.split_first()?;
        let mut rest = format.strip_prefix('"')?.strip_suffix('"')?;
        let mut next = 0;
        while let Some(at) = rest.find('{') {
            rest = &rest[at + 1..];
            if let Some(escaped) = rest.strip_prefix('{') {
                rest = escaped;
                continue;
            }
            let (placeholder, after) = rest.split_once('}')?;
            rest = after;
            let (name, spec) = placeholder.split_once(':').unwrap_or((placeholder, ""));
            if spec.contains('$') || spec.contains('*') {
                return None;
            }
            let position = match name {
                "" => {
                    next += 1;
                    Some(next - 1)
                }
                name => name.parse::<usize>().ok(),
            };
            let shown = match position {
                Some(position) => values.get(position)?.clone(),
                None => values
                    .iter()
                    .find_map(|value| {
                        let value = value.strip_prefix(name)?.trim_start().strip_prefix('=')?;
                        (!value.starts_with('=')).then(|| value.to_string())
                    })
                    .unwrap_or_else(|| name.to_string()),
            };
            let value = self.value(&parse_expression(&shown)?, bindings, depth)?;
            let is_read = if is_plain(&value.ty) {
                value.is_untouched()
            } else if spec.ends_with('?') {
                value.is_untouched() && self.is_derived(&value.ty, "Debug", 0)
            } else {
                self.displays(&value, depth)
            };
            if !is_read {
                return None;
            }
        }
        Some(Value::untouched("String"))
    }

    /// Whether the `Display` of `value`'s type is one `write!` that is read
    /// and shows nothing the change writes.
    fn displays(&self, value: &Value, depth: usize) -> bool {
        let read = || {
            let mut found = self.named("fmt", Some(&value.ty)).filter(|function| {
                matches!(&function.item.container, FunctionContainer::TraitImpl { trait_path, .. }
                    if trait_path.rsplit("::").next() == Some("Display"))
            });
            let (Some(function), None) = (found.next(), found.next()) else {
                return None;
            };
            if self.is_owner(function) || depth > DEPTH_LIMIT {
                return None;
            }
            let parse = parse_clean_source_file_memoized(function.body.as_str())?;
            let item = parse.tree().syntax().children().find_map(ast::Fn::cast)?;
            let ast::Expr::MacroExpr(call) = sole_expression(&item)? else {
                return None;
            };
            let call = call.macro_call()?;
            let arguments = macro_arguments(&call)?;
            let (sink, shown) = arguments.split_first()?;
            let inner = Bindings::from([("self".to_string(), value.clone())]);
            (last_name(call.path())? == "write" && function_parameters(function) == [sink.clone()])
                .then(|| self.renders(shown, &inner, depth + 1))?
        };
        read().is_some()
    }

    /// Whether `ty` is a struct of plain fields, or of structs like it, whose
    /// `method` (`eq`), or whose `Debug`, is not written by hand.
    fn is_derived(&self, ty: &str, method: &str, depth: usize) -> bool {
        let by_hand =
            self.index
                .functions()
                .iter()
                .any(|function| match &function.item.container {
                    FunctionContainer::TraitImpl { trait_path, .. } => {
                        self_type(function) == Some(ty)
                            && (function.name == method
                                || function.name == "drop"
                                || !method.is_empty() && trait_path.ends_with(method)
                                || method.is_empty()
                                    && matches!(function.name.as_str(), "clone" | "default"))
                    }
                    _ => false,
                });
        depth < DEPTH_LIMIT
            && !by_hand
            && self.fields_of(ty).is_some_and(|fields| {
                fields
                    .values()
                    .all(|ty| is_plain(ty) || self.is_derived(ty, method, depth + 1))
            })
    }

    /// The fields of the workspace's one struct `ty` with their types. A
    /// tuple struct names them by position.
    fn fields_of(&self, ty: &str) -> Option<BTreeMap<String, String>> {
        let mut found = self.items::<ast::Struct>("struct", ty);
        let (Some(item), None) = (found.next(), found.next()) else {
            return None;
        };
        let text = |ty: Option<ast::Type>| Some(ty?.syntax().text().to_string());
        match item.field_list()? {
            ast::FieldList::RecordFieldList(list) => list
                .fields()
                .map(|field| Some((field.name()?.text().to_string(), text(field.ty())?)))
                .collect(),
            ast::FieldList::TupleFieldList(list) => list
                .fields()
                .enumerate()
                .map(|(at, field)| Some((at.to_string(), text(field.ty())?)))
                .collect(),
        }
    }

    /// The items named `name` in the workspace's files.
    fn items<'s, T: HasName + 's>(
        &'s self,
        keyword: &'s str,
        name: &'s str,
    ) -> impl Iterator<Item = T> + 's {
        let files: Vec<_> = self
            .index
            .files()
            .values()
            .filter(|file| {
                let source = file.data().source.as_ref();
                source.contains(keyword) && contains_as_whole_word(source, name)
            })
            .filter_map(|file| parse_clean_source_file_memoized(file.data().source.as_ref()))
            .collect();
        files.into_iter().flat_map(move |parse| {
            parse
                .tree()
                .syntax()
                .descendants()
                .filter_map(T::cast)
                .filter(|item| item.name().is_some_and(|bound| bound.text() == name))
                .collect::<Vec<_>>()
        })
    }

    /// The functions named `name`, of the type `qualifier` when one is given.
    fn named<'s>(
        &'s self,
        name: &'s str,
        qualifier: Option<&'s str>,
    ) -> impl Iterator<Item = &'s FunctionSummary> + 's {
        self.index.functions().into_iter().filter(move |function| {
            function.name == name
                && qualifier.is_none_or(|qualifier| {
                    self_type(function) == Some(qualifier)
                        || self_type(function).is_none()
                            && !qualifier.starts_with(char::is_uppercase)
                })
        })
    }

    fn is_owner(&self, function: &FunctionSummary) -> bool {
        function.id == self.owner.id && function.start_line == self.owner.start_line
    }
}

/// `value` where a value of the type `ty` is declared.
fn typed(value: Value, ty: &str) -> Option<Value> {
    if is_plain(ty) {
        return (is_plain(&value.ty) || value.ty == INFERRED).then(|| Value {
            ty: ty.to_string(),
            ..value
        });
    }
    (value.ty == base_name(ty)).then_some(value)
}

fn base_name(ty: &str) -> &str {
    let ty = ty.trim_start_matches(['&', ' ']);
    ty.rsplit("::").next().unwrap_or(ty).trim()
}

fn is_plain(ty: &str) -> bool {
    let mut words = ty
        .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .filter(|word| !word.is_empty())
        .peekable();
    words.peek().is_some()
        && !ty.contains(['*', '(', '!'])
        && words.all(|word| PLAIN_TYPES.contains(&word))
}

fn resolved(name: String, bindings: &Bindings) -> String {
    match bindings.get("Self") {
        Some(own) if name == "Self" => own.ty.clone(),
        _ => name,
    }
}

fn self_type(function: &FunctionSummary) -> Option<&str> {
    match &function.item.container {
        FunctionContainer::Inherent { self_ty } | FunctionContainer::TraitImpl { self_ty, .. } => {
            Some(base_name(self_ty))
        }
        _ => None,
    }
}

fn last_name(path: Option<ast::Path>) -> Option<String> {
    Some(path?.segment()?.name_ref()?.text().to_string())
}

/// The name a call spells and the segment before it.
fn callee(call: &SyntaxNode) -> Option<(String, Option<String>)> {
    let ast::Expr::PathExpr(path) = ast::CallExpr::cast(call.clone())?.expr()? else {
        return None;
    };
    let path = path.path()?;
    // `Id::<T>::new` and `<T as Trait>::new` are not read.
    if path.syntax().descendants().any(|node| {
        ast::GenericArgList::can_cast(node.kind()) || ast::TypeAnchor::can_cast(node.kind())
    }) {
        return None;
    }
    let qualifier = last_name(path.qualifier())
        .filter(|name| !matches!(name.as_str(), "crate" | "self" | "super"));
    Some((last_name(Some(path))?, qualifier))
}

fn last_word(call: &SyntaxNode) -> String {
    callee(call).map(|(name, _)| name).unwrap_or_default()
}

/// The call `argument` is written in and its place there.
fn argument_of(argument: &SyntaxNode) -> Option<(SyntaxNode, usize)> {
    let list = ast::ArgList::cast(argument.parent()?)?;
    let position = list.args().position(|each| each.syntax() == argument)?;
    Some((list.syntax().parent()?, position))
}

/// The one expression a function's body is.
fn sole_expression(function: &ast::Fn) -> Option<ast::Expr> {
    let body = function.body()?;
    (body.statements().next().is_none() && body.modifier().is_none()).then(|| body.tail_expr())?
}

/// `s.clear()` and `s.truncate(0)`.
fn empties(call: &ast::MethodCallExpr, method: &str) -> bool {
    method == "clear"
        || method == "truncate"
            && call
                .arg_list()
                .is_some_and(|arguments| arguments.syntax().text() == "(0)")
}

/// Methods whose result may write the receiver later.
fn leaks_a_borrow(method: &str) -> bool {
    method.contains("mut") || matches!(method, "by_ref" | "drain" | "entry" | "borrow")
}

/// Whether the code inside `node` may run never or more than once.
fn is_conditional(node: &SyntaxNode) -> bool {
    let kind = node.kind();
    ast::BlockExpr::can_cast(kind)
        || ast::IfExpr::can_cast(kind)
        || ast::MatchExpr::can_cast(kind)
        || ast::ForExpr::can_cast(kind)
        || ast::WhileExpr::can_cast(kind)
        || ast::LoopExpr::can_cast(kind)
        || ast::ClosureExpr::can_cast(kind)
        || ast::ReturnExpr::can_cast(kind)
}

/// Whether `expr` is a block that binds `name` anew before it names it.
fn shadows(expr: &ast::Expr, name: &str) -> bool {
    let ast::Expr::BlockExpr(block) = expr else {
        return false;
    };
    let mentions = |node: &SyntaxNode| contains_as_whole_word(&node.text().to_string(), name);
    block
        .statements()
        .find(|statement| mentions(statement.syntax()))
        .is_some_and(|statement| match statement {
            ast::Stmt::LetStmt(binding) => {
                binding
                    .pat()
                    .is_some_and(|pattern| mentions(pattern.syntax()))
                    && !binding
                        .initializer()
                        .is_some_and(|initializer| mentions(initializer.syntax()))
            }
            _ => false,
        })
}
