//! Classes of the project: `new C(..)`, its fields, its methods and getters.
//!
//! An object of a class that writes to `this` after its constructor, or hands
//! `this` on, may change with every call. It is read only while a test runs in
//! order (`order.rs`). A class that extends another one stays unread.

use super::super::facts::WRITING_METHODS;
use super::super::values::Instance;
use super::*;
use oxc_ast_visit::{Visit, walk};

impl<'a> Run<'a> {
    /// `new C(..given)` for a class written in the scope `around`.
    pub(super) fn construct(
        &mut self,
        class: &'a Class<'a>,
        around: usize,
        given: Vec<Value<'a>>,
    ) -> Option<Value<'a>> {
        budget::spend(1)?;
        let changes = !self.is_steady(class);
        if changes && !self.order.running {
            return None;
        }
        let outside = self.outer_call;
        if outside.is_none() {
            self.outer_calls += 1;
            self.outer_call = Some(self.outer_calls);
        }
        let made = self.constructed(class, around, given, changes);
        self.outer_call = outside;
        made
    }

    fn constructed(
        &mut self,
        class: &'a Class<'a>,
        around: usize,
        given: Vec<Value<'a>>,
        changes: bool,
    ) -> Option<Value<'a>> {
        let new = Value::Instance(Rc::new(Instance {
            class,
            frame: around,
            members: std::cell::RefCell::default(),
            given: given.clone(),
            changes,
        }));
        let frame = self.frame(Some(around), false, vec![("this", Binding::Value(new))]);
        // The fields come first: a target that sets the constructor's own
        // `private x` before them gives a field that reads it another value,
        // so such a read finds nothing here.
        for element in &class.body.body {
            if let ClassElement::PropertyDefinition(field) = element
                && !field.r#static
                && !field.declare
            {
                let name = self.key(&field.key, field.computed, frame)?;
                let value = match &field.value {
                    Some(value) => self.value(value, frame)?,
                    None => Value::Undefined,
                };
                value.fits(1)?;
                self.write_member("this", name, value, frame)?;
            }
        }
        if let Some(constructor) = member_of(class, "constructor", false) {
            let constructor = self.role(constructor, Role::Constructor, frame)?;
            match self.call(&constructor, given)? {
                Value::Undefined => {}
                _ => return None,
            }
        }
        let made = self.read("this", frame)?;
        self.frames.get_mut(frame)?.lasting = true;
        Some(made)
    }

    fn role(
        &self,
        definition: &'a MethodDefinition<'a>,
        role: Role,
        frame: usize,
    ) -> Option<Value<'a>> {
        let Value::Func(function) = self.function(&definition.value, frame)? else {
            return None;
        };
        Some(Value::Func(Rc::new(Func {
            role,
            ..(*function).clone()
        })))
    }

    /// `object.name(..args)`; `None` for an object of another kind.
    pub(super) fn call_method(
        &mut self,
        object: &Value<'a>,
        name: &str,
        args: Vec<Value<'a>>,
    ) -> Option<Value<'a>> {
        let (class, around, on_class) = match object {
            Value::Instance(instance) => {
                if let Some(own) = instance.own(name) {
                    return self.call(&own, args);
                }
                (instance.class, instance.frame, false)
            }
            Value::Class(class, around) => (*class, *around, true),
            _ => return None,
        };
        let method = member_of(class, name, on_class)?;
        if method.kind != MethodDefinitionKind::Method {
            return None;
        }
        self.run_member(object, method, around, args)
    }

    fn run_member(
        &mut self,
        object: &Value<'a>,
        method: &'a MethodDefinition<'a>,
        around: usize,
        args: Vec<Value<'a>>,
    ) -> Option<Value<'a>> {
        let this = vec![("this", Binding::Value(object.clone()))];
        let frame = self.frame(Some(around), true, this);
        let method = self.role(method, Role::Method, frame)?;
        self.call(&method, args)
    }

    /// `object.name` where `name` is a getter of the object's class.
    pub(super) fn read_getter(
        &mut self,
        object: &Value<'a>,
        name: &str,
    ) -> Option<Option<Value<'a>>> {
        let Value::Instance(instance) = object else {
            return Some(None);
        };
        match member_of(instance.class, name, false) {
            Some(getter) if getter.kind == MethodDefinitionKind::Get => self
                .run_member(object, getter, instance.frame, Vec::new())
                .map(Some),
            _ => Some(None),
        }
    }

    /// What the constructor of the object a method runs on was given.
    pub(super) fn receiver_input(&self, function: &Func<'a>) -> Vec<Value<'a>> {
        match self.receiver(function) {
            Some(Value::Instance(instance)) => instance.given.clone(),
            _ => Vec::new(),
        }
    }

    /// The object a method runs on.
    pub(super) fn receiver(&self, function: &Func<'a>) -> Option<&Value<'a>> {
        match self.frames.get(function.frame)?.names.first() {
            Some((_, Binding::Value(this))) if function.role == Role::Method => Some(this),
            _ => None,
        }
    }

    /// What one member of a class comes to for `input`: the arguments of the
    /// constructor, `split` of them, then those of the member itself.
    pub(in super::super) fn member_outcome(
        &mut self,
        class: &Value<'a>,
        member: &str,
        split: usize,
        input: Vec<Value<'a>>,
    ) -> Option<Value<'a>> {
        self.order.left = None;
        if !self.order.stateful {
            return self.outcome_of_member(class, member, split, input);
        }
        for given in &input {
            // One call would change what the next one gets.
            if given.may_change()? {
                return None;
            }
        }
        self.in_order(|run| run.outcome_of_member(class, member, split, input))
    }

    fn outcome_of_member(
        &mut self,
        class: &Value<'a>,
        member: &str,
        split: usize,
        mut input: Vec<Value<'a>>,
    ) -> Option<Value<'a>> {
        let Value::Class(definition, around) = class else {
            return None;
        };
        self.thrown = None;
        let on_class = member_of(definition, member, true).is_some();
        let args = input.split_off(split.min(input.len()));
        let object = if on_class {
            class.clone()
        } else if member == "constructor" {
            let made = self.construct(definition, *around, args);
            return made.or_else(|| self.thrown.take());
        } else {
            // One the constructor refuses says nothing about the member.
            self.construct(definition, *around, input)?
        };
        let result = match self.read_getter(&object, member)? {
            Some(read) => Some(read),
            None => {
                let again = self.order.running.then(|| args.clone());
                let result = self.call_method(&object, member, args);
                // A new object may hold too little for the edit to show.
                if let (Some(_), Some(again)) = (&result, again) {
                    let read = self.call_method(&object, member, again).is_some();
                    if !read && self.thrown.take().is_none() {
                        return result;
                    }
                }
                result
            }
        };
        self.order.left = Some(object);
        result.or_else(|| self.thrown.take())
    }
}

/// The one member `name` of `class` that has a body.
pub(in super::super) fn member_of<'a>(
    class: &'a Class<'a>,
    name: &str,
    on_class: bool,
) -> Option<&'a MethodDefinition<'a>> {
    let mut named = class.body.body.iter().filter_map(|element| match element {
        ClassElement::MethodDefinition(method)
            if method.r#static == on_class
                && method.value.body.is_some()
                && key_text(&method.key).as_deref() == Some(name) =>
        {
            Some(&**method)
        }
        _ => None,
    });
    let first = named.next()?;
    named.next().is_none().then_some(first)
}

/// Whether `class` declares a method or a getter `name`.
pub(super) fn has_method(class: &Class<'_>, name: &str) -> bool {
    class.body.body.iter().any(|element| {
        matches!(element, ClassElement::MethodDefinition(method)
            if key_text(&method.key).as_deref() == Some(name))
    })
}

fn key_text(key: &PropertyKey<'_>) -> Option<String> {
    match key {
        PropertyKey::StaticIdentifier(name) => Some(name.name.to_string()),
        PropertyKey::PrivateIdentifier(name) => Some(format!("#{}", name.name)),
        PropertyKey::StringLiteral(name) => Some(name.value.to_string()),
        _ => None,
    }
}

/// Whether `class` declares `name` in any way, a parameter of the
/// constructor included.
pub(super) fn declares(class: &Class<'_>, name: &str) -> bool {
    class.body.body.iter().any(|element| match element {
        ClassElement::MethodDefinition(method) => {
            key_text(&method.key).is_none_or(|key| key == name)
                || method.value.params.items.iter().any(|parameter| {
                    is_member(parameter)
                        && parameter
                            .pattern
                            .get_identifier_name()
                            .is_none_or(|key| key == name)
                })
        }
        ClassElement::PropertyDefinition(field) => {
            key_text(&field.key).is_none_or(|key| key == name)
        }
        _ => true,
    })
}

/// `constructor(private x: number)`: the parameter is also a member.
pub(super) fn is_member(parameter: &FormalParameter<'_>) -> bool {
    parameter.accessibility.is_some() || parameter.readonly || parameter.r#override
}

/// Whether the reader can make and use objects of `class` at all.
pub(super) fn is_readable(class: &Class<'_>) -> bool {
    class.super_class.is_none()
        && class.decorators.is_empty()
        && !class.r#abstract
        && !class.declare
        && class.body.body.iter().all(|element| match element {
            ClassElement::MethodDefinition(method) => {
                method.decorators.is_empty()
                    && !method.computed
                    && method.kind != MethodDefinitionKind::Set
            }
            ClassElement::PropertyDefinition(field) => {
                field.decorators.is_empty() && !field.computed
            }
            ClassElement::TSIndexSignature(_) => true,
            ClassElement::StaticBlock(_) | ClassElement::AccessorProperty(_) => false,
        })
}

/// Whether nothing the class does changes one of its objects once the
/// constructor is done, or hands `this` to other code.
pub(super) fn is_steady(class: &Class<'_>) -> bool {
    if !is_readable(class) {
        return false;
    }
    let mut writes = Writes::default();
    writes.visit_class_body(&class.body);
    !writes.unread
        && writes.this == writes.this_read
        && writes.this_calls.iter().all(|name| has_method(class, name))
        && writes.written.iter().all(|name| {
            writes.fresh.contains(name) && writes.fresh_count(name) == writes.bound_count(name)
        })
}

/// What the code of a class writes to.
#[derive(Default)]
struct Writes {
    /// How often `this` stands anywhere, and how often a member is read of it.
    this: usize,
    this_read: usize,
    /// Names bound, and those bound to a new array or object.
    bound: Vec<String>,
    fresh: Vec<String>,
    /// Names whose members or items the code changes.
    written: Vec<String>,
    /// Methods named like one that writes, called on `this` itself.
    this_calls: Vec<String>,
    in_constructor: bool,
    functions: usize,
    unread: bool,
}

impl Writes {
    fn fresh_count(&self, name: &str) -> usize {
        self.fresh.iter().filter(|known| *known == name).count()
    }

    fn bound_count(&self, name: &str) -> usize {
        self.bound.iter().filter(|known| *known == name).count()
    }

    /// The code changes a member of `object`.
    fn changes(&mut self, object: &Expression<'_>) {
        match unwrapped_any(object) {
            Expression::Identifier(name) => self.written.push(name.name.to_string()),
            // The constructor's own code fills the object in.
            Expression::ThisExpression(_) if self.in_constructor && self.functions == 1 => {}
            _ => self.unread = true,
        }
    }
}

/// [`unwrapped`] for a borrow of any length.
fn unwrapped_any<'e, 'a>(expression: &'e Expression<'a>) -> &'e Expression<'a> {
    match expression {
        Expression::ParenthesizedExpression(inner) => unwrapped_any(&inner.expression),
        Expression::TSNonNullExpression(inner) => unwrapped_any(&inner.expression),
        Expression::TSAsExpression(inner) => unwrapped_any(&inner.expression),
        other => other,
    }
}

impl<'a> Visit<'a> for Writes {
    fn visit_class_element(&mut self, element: &ClassElement<'a>) {
        match element {
            ClassElement::MethodDefinition(method) => {
                let outer = self.in_constructor;
                self.in_constructor = method.kind == MethodDefinitionKind::Constructor;
                walk::walk_class_element(self, element);
                self.in_constructor = outer;
            }
            ClassElement::PropertyDefinition(_) => walk::walk_class_element(self, element),
            // `is_readable` has seen to the rest.
            _ => {}
        }
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
        self.functions += 1;
        walk::walk_function(self, function, flags);
        self.functions -= 1;
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.functions += 1;
        walk::walk_arrow_function_expression(self, arrow);
        self.functions -= 1;
    }

    fn visit_this_expression(&mut self, _: &ThisExpression) {
        self.this += 1;
    }

    fn visit_member_expression(&mut self, member: &MemberExpression<'a>) {
        if matches!(
            unwrapped_any(member.object()),
            Expression::ThisExpression(_)
        ) {
            self.this_read += 1;
        }
        walk::walk_member_expression(self, member);
    }

    fn visit_binding_identifier(&mut self, name: &BindingIdentifier<'a>) {
        self.bound.push(name.name.to_string());
    }

    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if let (Some(name), Some(init)) = (declarator.id.get_identifier_name(), &declarator.init)
            && matches!(
                unwrapped_any(init),
                Expression::ArrayExpression(_)
                    | Expression::ObjectExpression(_)
                    | Expression::NewExpression(_)
            )
        {
            self.fresh.push(name.to_string());
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
        if let Some(member) = target.as_member_expression() {
            self.changes(member.object());
        }
        walk::walk_simple_assignment_target(self, target);
    }

    fn visit_unary_expression(&mut self, unary: &UnaryExpression<'a>) {
        self.unread |= unary.operator == UnaryOperator::Delete;
        walk::walk_unary_expression(self, unary);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Some(member) = call.callee.as_member_expression()
            && let Some(method) = member.static_property_name()
            && WRITING_METHODS.contains(&method)
        {
            match unwrapped_any(member.object()) {
                Expression::ThisExpression(_) => self.this_calls.push(method.to_string()),
                Expression::Identifier(name) => self.written.push(name.name.to_string()),
                // `[...this.items].sort()` changes a copy; `this.items.sort()`
                // does not.
                object if makes_new_array(object) => {}
                _ => self.unread = true,
            }
        }
        self.unread |= matches!(&call.callee, Expression::Super(_));
        walk::walk_call_expression(self, call);
    }
}

/// Array methods that give back the array they are called on.
const GIVES_ITSELF: [&str; 5] = ["copyWithin", "fill", "reverse", "sort", "valueOf"];

/// Methods whose first argument is a value, not a callback.
const TAKES_A_VALUE: [&str; 14] = [
    "add", "at", "concat", "delete", "get", "has", "includes", "indexOf", "join", "push", "set",
    "slice", "splice", "unshift",
];

/// Whether code of `class` may give the array or object in `member` to other
/// code: it uses `this.member` in another way than to read one part of it, to
/// go through it, or to set it anew.
pub(super) fn hands_out(class: &Class<'_>, member: &str, held: &Value<'_>) -> bool {
    if !held.has_identity() {
        return false;
    }
    let mut uses = Uses {
        member,
        all: 0,
        kept: 0,
        in_constructor: false,
        this: 0,
        this_read: 0,
    };
    uses.visit_class_body(&class.body);
    uses.all != uses.kept || uses.this != uses.this_read
}

/// How the code of a class uses one member of `this`.
struct Uses<'m> {
    member: &'m str,
    all: usize,
    kept: usize,
    in_constructor: bool,
    /// How often `this` stands anywhere, and how often a known member is read
    /// of it.
    this: usize,
    this_read: usize,
}

impl Uses<'_> {
    fn is_it(&self, object: &Expression<'_>) -> bool {
        (unwrapped_any(object).as_member_expression()).is_some_and(|member| self.names_it(member))
    }

    fn names_it(&self, member: &MemberExpression<'_>) -> bool {
        matches!(
            unwrapped_any(member.object()),
            Expression::ThisExpression(_)
        ) && member_name(member).as_deref() == Some(self.member)
    }
}

fn member_name(member: &MemberExpression<'_>) -> Option<String> {
    match member {
        MemberExpression::PrivateFieldExpression(member) => Some(format!("#{}", member.field.name)),
        member => member.static_property_name().map(str::to_string),
    }
}

impl<'a> Visit<'a> for Uses<'_> {
    fn visit_method_definition(&mut self, method: &MethodDefinition<'a>) {
        let outer = self.in_constructor;
        self.in_constructor = method.kind == MethodDefinitionKind::Constructor;
        walk::walk_method_definition(self, method);
        self.in_constructor = outer;
    }

    fn visit_this_expression(&mut self, _: &ThisExpression) {
        self.this += 1;
    }

    fn visit_member_expression(&mut self, member: &MemberExpression<'a>) {
        if matches!(
            unwrapped_any(member.object()),
            Expression::ThisExpression(_)
        ) && member_name(member).is_some()
        {
            self.this_read += 1;
        }
        self.all += usize::from(self.names_it(member));
        if self.is_it(member.object())
            && !member_name(member).is_some_and(|name| GIVES_ITSELF.contains(&name.as_str()))
        {
            self.kept += 1;
        }
        walk::walk_member_expression(self, member);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        // `this.items.forEach(f)` gives `f` the array itself.
        if let Some(member) = call.callee.as_member_expression()
            && self.is_it(member.object())
            && (call.arguments.first()).is_some_and(|first| {
                matches!(first, Argument::Identifier(_))
                    && !member_name(member)
                        .is_some_and(|name| TAKES_A_VALUE.contains(&name.as_str()))
            })
        {
            self.all += 1;
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_expression_statement(&mut self, statement: &ExpressionStatement<'a>) {
        if let Expression::AssignmentExpression(set) = &statement.expression
            && (set.left.as_member_expression()).is_some_and(|member| self.names_it(member))
            && (self.in_constructor
                || !matches!(unwrapped_any(&set.right), Expression::Identifier(_)))
        {
            self.kept += 1;
        }
        walk::walk_expression_statement(self, statement);
    }

    fn visit_spread_element(&mut self, spread: &SpreadElement<'a>) {
        self.kept += usize::from(self.is_it(&spread.argument));
        walk::walk_spread_element(self, spread);
    }

    fn visit_for_of_statement(&mut self, each: &ForOfStatement<'a>) {
        self.kept += usize::from(self.is_it(&each.right));
        walk::walk_for_of_statement(self, each);
    }
}
