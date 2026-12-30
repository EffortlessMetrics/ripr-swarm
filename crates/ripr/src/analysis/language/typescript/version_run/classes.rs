//! Objects made with `new` from a plain class of a file being read.
//!
//! Fields, constructor parameters with an access modifier, methods and
//! getters are followed, private ones included. A class that extends another,
//! has decorators, computed names or a setter being written, and a member that
//! is not there, end the reading.

use super::budget;
use super::interpreter::{Binding, Run, unwrapped};
use super::values::{Func, Value};
use oxc_ast::ast::*;
use std::cell::RefCell;
use std::rc::Rc;

/// Objects one reading may make. A chain of them is dropped by recursion.
const MADE: usize = 64;

/// Marks a private name, which no other member can have.
const PRIVATE: char = '\0';

#[derive(Clone)]
pub(super) struct ClassOf<'a> {
    pub(super) class: &'a Class<'a>,
    /// The frame the class was written in.
    pub(super) frame: usize,
}

pub(super) struct Instance<'a> {
    of: ClassOf<'a>,
    fields: RefCell<Vec<(String, Value<'a>)>>,
}

impl<'a> Instance<'a> {
    fn method(&self, name: &str, kind: MethodDefinitionKind) -> Option<&'a Function<'a>> {
        // Of two with one name the last counts.
        self.of.class.body.body.iter().rev().find_map(|element| {
            let ClassElement::MethodDefinition(method) = element else {
                return None;
            };
            let named = !method.r#static && method.kind == kind;
            (named && key_name(&method.key).as_deref() == Some(name) && method.value.body.is_some())
                .then_some(&*method.value)
        })
    }

    fn has_accessor(&self, name: &str) -> bool {
        self.method(name, MethodDefinitionKind::Get).is_some()
            || self.method(name, MethodDefinitionKind::Set).is_some()
    }

    /// Whether every field may be held `depth` levels deep.
    pub(super) fn fits(&self, depth: usize) -> Option<()> {
        self.fields
            .try_borrow()
            .ok()?
            .iter()
            .try_for_each(|(_, field)| field.fits(depth + 1))
    }
}

pub(super) fn private_name(name: &str) -> String {
    format!("{PRIVATE}{name}")
}

fn key_name(key: &PropertyKey<'_>) -> Option<String> {
    match key {
        PropertyKey::StaticIdentifier(name) => Some(name.name.to_string()),
        PropertyKey::PrivateIdentifier(name) => Some(private_name(name.name.as_str())),
        PropertyKey::StringLiteral(name) => Some(name.value.to_string()),
        _ => None,
    }
}

/// Whether the reader knows everything making an object of `class` does.
fn is_plain(class: &Class<'_>) -> bool {
    class.super_class.is_none()
        && class.decorators.is_empty()
        && !class.r#abstract
        && !class.declare
        && class.body.body.iter().all(|element| match element {
            ClassElement::MethodDefinition(method) => {
                method.decorators.is_empty()
                    && !method.computed
                    && key_name(&method.key).is_some()
                    && method
                        .value
                        .params
                        .items
                        .iter()
                        .all(|parameter| parameter.decorators.is_empty())
            }
            ClassElement::PropertyDefinition(field) => {
                field.decorators.is_empty() && !field.computed && key_name(&field.key).is_some()
            }
            ClassElement::TSIndexSignature(_) => true,
            ClassElement::StaticBlock(_) | ClassElement::AccessorProperty(_) => false,
        })
}

impl<'a> Run<'a> {
    pub(super) fn make(&mut self, made: &'a NewExpression<'a>, frame: usize) -> Option<Value<'a>> {
        let Value::Class(of) = self.value(&made.callee, frame)? else {
            return None;
        };
        let args = self.arguments(&made.arguments, frame)?;
        if !is_plain(of.class) || self.made >= MADE {
            return None;
        }
        self.made += 1;
        let object = Rc::new(Instance {
            of: (*of).clone(),
            fields: RefCell::default(),
        });
        let this = Value::Instance(object.clone());
        let scope = self.frame(
            Some(of.frame),
            false,
            vec![("this", Binding::Value(this.clone()))],
        );
        for element in &of.class.body.body {
            let ClassElement::PropertyDefinition(field) = element else {
                continue;
            };
            if field.r#static || field.declare {
                continue;
            }
            let value = match &field.value {
                Some(value) => self.value(value, scope)?,
                None => Value::Undefined,
            };
            self.set_field(&object, &key_name(&field.key)?, value)?;
        }
        let constructor = object.method("constructor", MethodDefinitionKind::Constructor);
        if let Some(constructor) = constructor {
            let constructor = self.method_of(constructor, &object)?;
            if !matches!(self.call(&constructor, args)?, Value::Undefined) {
                return None;
            }
        }
        // An arrow function kept in a field outlives the making.
        Some(this)
    }

    fn method_of(&self, method: &'a Function<'a>, object: &Rc<Instance<'a>>) -> Option<Value<'a>> {
        let Value::Func(method) = self.function(method, object.of.frame)? else {
            return None;
        };
        Some(Value::Func(Rc::new(Func {
            this: Some(object.clone()),
            ..(*method).clone()
        })))
    }

    /// `constructor(private readonly limit: number)` sets a field.
    pub(super) fn parameter_fields(&mut self, function: &Func<'a>, frame: usize) -> Option<()> {
        for parameter in &function.params.items {
            if parameter.accessibility.is_none() && !parameter.readonly {
                continue;
            }
            let object = function.this.as_ref()?;
            let name = parameter.pattern.get_binding_identifier()?.name.as_str();
            let value = self.read(name, frame)?;
            self.set_field(object, name, value)?;
        }
        Some(())
    }

    /// A field or what a getter gives. A name the object does not have may be
    /// one the class sets later, or a method taken off its object.
    pub(super) fn field(&mut self, object: &Rc<Instance<'a>>, name: &str) -> Option<Value<'a>> {
        if let Some(getter) = object.method(name, MethodDefinitionKind::Get) {
            let getter = self.method_of(getter, object)?;
            return self.call(&getter, Vec::new());
        }
        let fields = object.fields.try_borrow().ok()?;
        budget::spend_names(fields.len())?;
        fields
            .iter()
            .find(|(known, _)| known == name)
            .map(|(_, value)| value.clone())
    }

    pub(super) fn set_field(
        &mut self,
        object: &Rc<Instance<'a>>,
        name: &str,
        value: Value<'a>,
    ) -> Option<()> {
        if object.has_accessor(name) || name.starts_with("__") {
            return None;
        }
        value.fits(1)?;
        let mut fields = object.fields.try_borrow_mut().ok()?;
        budget::spend_names(fields.len())?;
        match fields.iter_mut().find(|(known, _)| known == name) {
            Some(slot) => slot.1 = value,
            None => fields.push((name.to_string(), value)),
        }
        Some(())
    }

    pub(super) fn call_method(
        &mut self,
        object: &Rc<Instance<'a>>,
        name: &str,
        args: Vec<Value<'a>>,
    ) -> Option<Value<'a>> {
        let own = object
            .fields
            .try_borrow()
            .ok()?
            .iter()
            .find(|(known, _)| known == name)
            .map(|(_, value)| value.clone());
        let method = match own {
            Some(function) => function,
            None => {
                let method = object.method(name, MethodDefinitionKind::Method)?;
                self.method_of(method, object)?
            }
        };
        self.call(&method, args)
    }

    /// `Account.open(5)`. In a static method `this` has no value here.
    pub(super) fn call_static(
        &mut self,
        of: &ClassOf<'a>,
        name: &str,
        args: Vec<Value<'a>>,
    ) -> Option<Value<'a>> {
        if !is_plain(of.class) {
            return None;
        }
        let mut named = of.class.body.body.iter().filter_map(|element| {
            let (key, method) = match element {
                ClassElement::MethodDefinition(method) if method.r#static => {
                    (&method.key, Some(method))
                }
                ClassElement::PropertyDefinition(field) if field.r#static => (&field.key, None),
                _ => return None,
            };
            (key_name(key).as_deref() == Some(name)).then_some(method)
        });
        // Overloads and a field of the same name stay unread.
        let (Some(Some(method)), None) = (named.next(), named.next()) else {
            return None;
        };
        if method.kind != MethodDefinitionKind::Method {
            return None;
        }
        let method = self.function(&method.value, of.frame)?;
        self.call(&method, args)
    }

    /// Changes in place what `target` names: a local of a running call, or a
    /// field of an object (`this.items`, `this.byName`).
    pub(super) fn change<R>(
        &mut self,
        target: &'a Expression<'a>,
        frame: usize,
        with: impl FnOnce(&mut Value<'a>) -> Option<R>,
    ) -> Option<R> {
        let target = unwrapped(target);
        if let Expression::Identifier(name) = target {
            return with(self.held(name.name.as_str(), frame)?);
        }
        let member = target.as_member_expression()?;
        let Value::Instance(object) = self.value(member.object(), frame)? else {
            return None;
        };
        let name = self.member_name(member, frame)?;
        if object.has_accessor(&name) {
            return None;
        }
        let mut fields = object.fields.try_borrow_mut().ok()?;
        let (_, value) = fields.iter_mut().find(|(known, _)| *known == name)?;
        with(value)
    }
}

/// `this`, a name, or a chain of plain members on one: reading it twice reads
/// the same place.
pub(super) fn is_place(expression: &Expression<'_>) -> bool {
    match unwrapped_place(expression) {
        Expression::Identifier(_) | Expression::ThisExpression(_) => true,
        Expression::StaticMemberExpression(member) => !member.optional && is_place(&member.object),
        Expression::PrivateFieldExpression(member) => !member.optional && is_place(&member.object),
        _ => false,
    }
}

fn unwrapped_place<'e, 'a>(expression: &'e Expression<'a>) -> &'e Expression<'a> {
    match expression {
        Expression::ParenthesizedExpression(inner) => unwrapped_place(&inner.expression),
        Expression::TSNonNullExpression(inner) => unwrapped_place(&inner.expression),
        Expression::TSAsExpression(inner) => unwrapped_place(&inner.expression),
        other => other,
    }
}
