//! Runs `Cart(1000).big(3)`: a plain method on an object its test builds.
//!
//! The object is never a value of its own. `__init__` runs with the arguments
//! of the test, and each `self.limit = ...` becomes a name `self.limit` that
//! the method reads. A method that changes `self`, hands it on or calls another
//! method through it is not read, so every call finds the object as `__init__`
//! left it.

use super::super::PythonOwner;
use super::super::module_constants::visit_exprs_in_statements;
use super::{
    Answer, BTreeMap, BTreeSet, Expr, Function, Module, ModuleBindingFacts, Names, Run, Stmt,
    Value, ast,
};

/// Hooks that decide what an attribute holds or what building an object does.
const HOOKS: [&str; 6] = [
    "__new__",
    "__setattr__",
    "__getattribute__",
    "__init_subclass__",
    "__set_name__",
    "__del__",
];

/// A module-level class without bases, decorators or attribute hooks.
pub(super) struct Class<'a> {
    pub(super) methods: BTreeMap<&'a str, Function<'a>>,
    /// The getters of `@property` (#22970).
    properties: BTreeMap<&'a str, Function<'a>>,
    /// Values every object starts with.
    fields: BTreeMap<&'a str, &'a Expr>,
    /// Every name the class body binds to something else than a plain value:
    /// a property of that name would answer for the object.
    defined: BTreeSet<&'a str>,
    /// Every attribute name the module spells.
    reached: BTreeSet<String>,
}

impl<'a> Class<'a> {
    /// `None` for a class whose objects may not be what `__init__` makes them.
    pub(super) fn read(
        class: &'a ast::StmtClassDef,
        module: &[Stmt],
        names: &ModuleBindingFacts,
    ) -> Option<Self> {
        let name = class.name.as_str();
        let plain_base = |base: &Expr| {
            matches!(base, Expr::Name(base) if base.id.as_str() == "object")
                && names.unbound("object")
        };
        if !names.bound_once(name)
            || !class.decorator_list.is_empty()
            || !class.keywords.is_empty()
            || !class.bases.iter().all(plain_base)
            || handed_on(name, module)
        {
            return None;
        }
        let mut read = Self {
            methods: BTreeMap::new(),
            properties: BTreeMap::new(),
            fields: BTreeMap::new(),
            defined: BTreeSet::new(),
            reached: BTreeSet::new(),
        };
        visit_exprs_in_statements(module, &mut |part| {
            if let Expr::Attribute(attribute) = part {
                read.reached.insert(attribute.attr.to_string());
            }
        });
        let mut twice = false;
        for statement in &class.body {
            match statement {
                Stmt::FunctionDef(function) => {
                    let name = function.name.as_str();
                    twice |= !read.defined.insert(name);
                    let property = matches!(function.decorator_list.as_slice(),
                        [Expr::Name(decorator)] if decorator.id.as_str() == "property")
                        && names.unbound("property");
                    if function.decorator_list.is_empty() && !names.may_assign_attribute(name) {
                        read.methods.insert(name, Function::of(function));
                    } else if property && !names.may_assign_attribute(name) {
                        read.properties.insert(name, Function::of(function));
                    }
                }
                Stmt::AsyncFunctionDef(function) => {
                    twice |= !read.defined.insert(function.name.as_str());
                }
                Stmt::ClassDef(class) => twice |= !read.defined.insert(class.name.as_str()),
                Stmt::Assign(assign) => {
                    let [Expr::Name(target)] = assign.targets.as_slice() else {
                        return None;
                    };
                    twice |= !read.field(target.id.as_str(), &assign.value);
                }
                Stmt::AnnAssign(assign) => {
                    let Expr::Name(target) = assign.target.as_ref() else {
                        return None;
                    };
                    if let Some(value) = &assign.value {
                        twice |= !read.field(target.id.as_str(), value);
                    }
                }
                Stmt::Expr(expression)
                    if matches!(expression.value.as_ref(), Expr::Constant(_)) => {}
                Stmt::Pass(_) => {}
                _ => return None,
            }
        }
        let hooked = HOOKS.iter().any(|hook| read.defined.contains(hook));
        (!twice && !hooked).then_some(read)
    }

    /// Whether the class body binds `name` for the first time.
    fn field(&mut self, name: &'a str, value: &'a Expr) -> bool {
        let new = !self.defined.contains(name) && !self.fields.contains_key(name);
        if matches!(value, Expr::Constant(_)) {
            self.fields.insert(name, value);
        } else {
            self.defined.insert(name);
        }
        new
    }
}

/// The positional and the keyword arguments of one call.
pub(super) type Arguments = (Vec<Value>, Vec<(String, Value)>);

/// One call of the changed function.
#[derive(Clone)]
pub(super) struct Given {
    /// What a method's object is built from.
    pub(super) object: Option<Arguments>,
    pub(super) call: Arguments,
}

impl Given {
    /// The call as Python writes it, when every argument can be shown.
    pub(super) fn text(&self, owner: &PythonOwner) -> Option<String> {
        let call = |name: &str, (positional, keywords): &Arguments| {
            let named = keywords
                .iter()
                .map(|(name, value)| Some(format!("{name}={}", value.repr()?)));
            let given = positional.iter().map(Value::repr).chain(named);
            let given = given.collect::<Option<Vec<_>>>()?.join(", ");
            Some(format!("{name}({given})"))
        };
        if is_property(owner) {
            let object = call(&owner.class_path, self.object.as_ref()?)?;
            return Some(format!("{object}.{}", owner.name));
        }
        let called = call(&owner.name, &self.call)?;
        match &self.object {
            None => Some(called),
            Some(object) => Some(format!("{}.{called}", call(&owner.class_path, object)?)),
        }
    }
}

/// The changed function in one version of its module.
#[derive(Clone, Copy)]
pub(super) struct Subject<'m, 'a> {
    pub(super) module: &'m Module<'a>,
    pub(super) owner: &'m PythonOwner,
    /// What a method's object is built from.
    pub(super) object: Option<&'m Arguments>,
}

impl Subject<'_, '_> {
    /// How the call ends and the module's names it read.
    pub(super) fn answer(
        &self,
        positional: Vec<Value>,
        keywords: Vec<(String, Value)>,
    ) -> Option<(Answer, BTreeSet<String>)> {
        let given = Given {
            object: self.object.cloned(),
            call: (positional, keywords),
        };
        self.module.answer(self.owner, &given)
    }
}

impl<'a> Module<'a> {
    /// The changed function or method.
    pub(super) fn changed(&self, owner: &PythonOwner) -> Option<Function<'a>> {
        let name = owner.name.as_str();
        if owner.class_path.is_empty() {
            let async_too = self.functions.get(name).or(self.coroutines.get(name));
            return async_too.copied();
        }
        let class = self.classes.get(owner.class_path.as_str())?;
        // Python calls these without spelling them.
        let implicit = name.starts_with("__");
        let functions = if is_property(owner) {
            &class.properties
        } else {
            &class.methods
        };
        let function = functions.get(name).filter(|_| !implicit)?;
        // Nothing else in the module may call it, on whatever object.
        (!class.reached.contains(name)).then_some(*function)
    }

    /// The parameters the changed method's object is built with.
    pub(super) fn built_with(&self, owner: &PythonOwner) -> Option<&'a ast::Arguments> {
        let class = self.classes.get(owner.class_path.as_str())?;
        Some(class.methods.get("__init__")?.args)
    }

    /// How the changed function ends for `given`, and the module's names it read.
    pub(super) fn answer(
        &self,
        owner: &PythonOwner,
        given: &Given,
    ) -> Option<(Answer, BTreeSet<String>)> {
        let mut run = Run::new(self);
        let returned = match &given.object {
            None => {
                let function = self.changed(owner)?;
                run.run_function(&function, None, &mut Names::new(), &given.call)
            }
            Some(object) if is_property(owner) => {
                run.property(&owner.class_path, object, &owner.name)
            }
            Some(object) => run.method(&owner.class_path, object, &owner.name, &given.call),
        };
        Some((run.end(returned)?, run.read))
    }
}

/// Whether the module gives the class itself to a call that may change it.
fn handed_on(class: &str, module: &[Stmt]) -> bool {
    let names_class =
        |expression: &Expr| matches!(expression, Expr::Name(name) if name.id.as_str() == class);
    let mut handed = false;
    visit_exprs_in_statements(module, &mut |part| {
        if let Expr::Call(call) = part {
            let looks = matches!(call.func.as_ref(), Expr::Name(name)
                if matches!(name.id.as_str(), "isinstance" | "issubclass"));
            handed |= !looks
                && (call.args.iter().any(names_class)
                    || call
                        .keywords
                        .iter()
                        .any(|keyword| names_class(&keyword.value)));
        }
    });
    handed
}

/// The name an object's attribute has in a run.
pub(super) fn attribute_name(object: &str, attribute: &str) -> String {
    format!("{object}.{attribute}")
}

/// The name that says `object` may be given attributes: `__init__` runs.
fn building(object: &str) -> String {
    attribute_name(object, "")
}

/// `self.limit = value`, in `__init__` only.
pub(super) fn bind_attribute(
    target: &ast::ExprAttribute,
    value: Value,
    names: &mut Names,
) -> Option<()> {
    let Expr::Name(object) = target.value.as_ref() else {
        return None;
    };
    let object = object.id.as_str();
    if names.contains_key(object) || !names.contains_key(&building(object)) {
        return None;
    }
    names.insert(attribute_name(object, target.attr.as_str()), value);
    Some(())
}

impl Run<'_, '_> {
    /// The value of `self.limit`.
    pub(super) fn attribute(&mut self, read: &ast::ExprAttribute, names: &Names) -> Option<Value> {
        let Expr::Name(object) = read.value.as_ref() else {
            return None;
        };
        let object = object.id.as_str();
        // A local may have taken the object's name.
        if names.contains_key(object) {
            return None;
        }
        let value = names.get(&attribute_name(object, read.attr.as_str()))?;
        self.read.insert(read.attr.to_string());
        self.copy(value)
    }

    /// The result of `class(*object).method(*given)`.
    pub(super) fn method(
        &mut self,
        class: &str,
        object: &Arguments,
        method: &str,
        given: &Arguments,
    ) -> Option<Value> {
        let function = *self.module.classes.get(class)?.methods.get(method)?;
        self.on_object(class, object, &function, given)
    }

    /// The value `class(*object).name` reads, where `name` is a `@property`.
    pub(super) fn property(
        &mut self,
        class: &str,
        object: &Arguments,
        name: &str,
    ) -> Option<Value> {
        let function = *self.module.classes.get(class)?.properties.get(name)?;
        self.on_object(class, object, &function, &(Vec::new(), Vec::new()))
    }

    /// Builds `class(*object)` and runs `function` on it with `given`.
    fn on_object(
        &mut self,
        class: &str,
        object: &Arguments,
        function: &Function<'_>,
        given: &Arguments,
    ) -> Option<Value> {
        let read = self.module.classes.get(class)?;
        let mut held = Names::new();
        for (name, value) in &read.fields {
            let value = self.value(value, &Names::new())?;
            held.insert((*name).to_string(), value);
        }
        self.read.insert("__init__".to_string());
        match read.methods.get("__init__") {
            Some(init) => {
                let this = first_parameter(init)?;
                let mut names = under(this, &held);
                names.insert(building(this), Value::None);
                self.run_function(init, Some(this), &mut names, object)?;
                let prefix = building(this);
                for (name, value) in names {
                    let Some(name) = name.strip_prefix(&prefix).filter(|name| !name.is_empty())
                    else {
                        continue;
                    };
                    // A property or a method of the name would answer instead.
                    if read.defined.contains(name) {
                        return None;
                    }
                    held.insert(name.to_string(), value);
                }
            }
            None if read.defined.contains("__init__") => return None,
            None if object.0.is_empty() && object.1.is_empty() => {}
            None => return None,
        }
        // One list under two attributes would change under both.
        if held.values().any(nests_container) {
            return None;
        }
        let this = first_parameter(function)?;
        self.run_function(function, Some(this), &mut under(this, &held), given)
    }
}

/// Whether the owner is a `@property` of a class at the module's top level.
pub(super) fn is_property(owner: &PythonOwner) -> bool {
    matches!(owner.owner_kind, Some(crate::domain::OwnerKind::Method))
        && matches!(owner.decorators.as_slice(), [decorator] if decorator == "property")
        && !owner.class_path.is_empty()
        && !owner.class_path.contains('.')
}

/// Whether `value` holds a list or dict inside another value.
fn nests_container(value: &Value) -> bool {
    let inside =
        |item: &Value| matches!(item, Value::List(_) | Value::Dict(_)) || nests_container(item);
    match value {
        Value::List(items) | Value::Tuple(items) => items.iter().any(inside),
        Value::Dict(entries) => entries.iter().any(|(_, item)| inside(item)),
        _ => false,
    }
}

/// The attributes as names of a method whose object is called `this`.
fn under(this: &str, held: &Names) -> Names {
    held.iter()
        .map(|(name, value)| (attribute_name(this, name), value.clone()))
        .collect()
}

/// The name a method gives its object.
fn first_parameter<'a>(function: &Function<'a>) -> Option<&'a str> {
    let first = function
        .args
        .posonlyargs
        .iter()
        .chain(&function.args.args)
        .next()?;
    first.default.is_none().then(|| first.def.arg.as_str())
}

#[cfg(test)]
mod tests;
