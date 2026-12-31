//! What the variables of a test file hold, as far as a spy on one of them
//! needs it (#22377): `repo` in `jest.spyOn(repo, 'save')` is a `Repo` when
//! every value the file gives it is one.

use std::collections::{BTreeMap, BTreeSet};

use oxc_ast::ast::{
    Argument, ArrayExpressionElement, BindingIdentifier, BindingPattern, CallExpression,
    Expression, ImportDeclaration, ImportDeclarationSpecifier, ObjectExpression,
    ObjectPropertyKind, TSType, TSTypeAnnotation, TSTypeName, TSTypeQuery, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};

/// Globals whose members no class method can be.
const GLOBAL_OBJECTS: [&str; 14] = [
    "globalThis",
    "global",
    "console",
    "Math",
    "Date",
    "JSON",
    "process",
    "performance",
    "window",
    "document",
    "localStorage",
    "sessionStorage",
    "crypto",
    "navigator",
];

/// Node modules imported without the `node:` prefix.
const NODE_MODULES: [&str; 7] = ["fs", "fs/promises", "path", "os", "crypto", "http", "https"];

/// Calls that make a mock of the type they name: `createMock<Repo>()`.
const MOCK_MAKERS: [&str; 3] = ["createMock", "mock", "mockDeep"];

/// Calls that answer a TypeORM repository.
const LIBRARY_GETTERS: [&str; 3] = ["getRepository", "getTreeRepository", "getMongoRepository"];

/// Calls that answer an instance of the class they are given.
const INSTANCE_GETTERS: [&str; 4] = ["get", "resolve", "inject", "createInstance"];

#[derive(Default)]
struct Held {
    /// The bindings of the name that this reader placed.
    placed: usize,
    /// Classes it is given an instance of.
    classes: BTreeSet<String>,
    /// Those of `classes` that an injector gives: `module.get(Repo)`.
    injected: BTreeSet<String>,
    /// Variables it is given: `target = users`.
    given: BTreeSet<String>,
    /// Every name in the types it is declared with.
    types: BTreeSet<String>,
    /// The types it is declared as: `Repo` for `jest.Mocked<Repo>`, `Store`
    /// for `Store<Item>`.
    declared: Vec<String>,
    /// One of its declarations has no type and shows no fixed value, so the
    /// type of another declaration of the name says nothing about it.
    untyped: bool,
    /// It holds an object literal or a module at some point.
    plain: bool,
    /// It is given a value that names no class.
    unknown: bool,
}

#[derive(Default)]
pub(super) struct Holders {
    bindings: BTreeMap<String, usize>,
    /// How many of `bindings` are an import or a class declaration.
    class_bindings: BTreeMap<String, usize>,
    held: BTreeMap<String, Held>,
    values: BTreeSet<String>,
    /// What a testing module gives for a class: `{ provide: Repo, useValue: repo }`.
    provided: BTreeMap<String, Vec<Provided>>,
    /// Classes whose provider the file shows: `providers: [Repo]`.
    listed: BTreeSet<String>,
}

enum Provided {
    Class(String),
    Variable(String),
    Unread,
}

impl Holders {
    pub(super) fn bind(&mut self, name: &BindingIdentifier<'_>) {
        *self.bindings.entry(name.name.to_string()).or_default() += 1;
    }

    pub(super) fn declare_class(&mut self, name: &str) {
        *self.class_bindings.entry(name.to_string()).or_default() += 1;
    }

    pub(super) fn declare(&mut self, declarator: &VariableDeclarator<'_>) {
        let BindingPattern::BindingIdentifier(name) = &declarator.id else {
            self.require(declarator);
            return;
        };
        let held = self.held.entry(name.name.to_string()).or_default();
        held.placed += 1;
        if let Some(classes) = declarator
            .type_annotation
            .as_ref()
            .and_then(|annotation| named_types(annotation))
        {
            held.types.extend(classes);
        }
        match &declarator.type_annotation {
            Some(annotation) => declared_types(&annotation.type_annotation, &mut held.declared),
            None => held.untyped |= !shows_fixed_value(declarator),
        }
        if let Some(value) = &declarator.init {
            held.give(value);
        }
    }

    /// `const { Repo, log } = require('./repo')` gives what an import does.
    fn require(&mut self, declarator: &VariableDeclarator<'_>) {
        let BindingPattern::ObjectPattern(pattern) = &declarator.id else {
            return;
        };
        let loads = declarator.init.as_ref().is_some_and(|value| {
            matches!(value, Expression::CallExpression(call)
                if matches!(&call.callee, Expression::Identifier(name) if name.name == "require")
                    && matches!(call.arguments.as_slice(), [Argument::StringLiteral(_)]))
        });
        if !loads || !declarator.kind.is_const() {
            return;
        }
        for property in &pattern.properties {
            if let BindingPattern::BindingIdentifier(local) = &property.value {
                self.declare_class(&local.name);
                let held = self.held.entry(local.name.to_string()).or_default();
                held.placed += 1;
                held.unknown = true;
                held.untyped = true;
            }
        }
    }

    pub(super) fn assign(&mut self, name: &str, value: &Expression<'_>) {
        let held = self.held.entry(name.to_string()).or_default();
        held.placed += 1;
        held.give(value);
    }

    pub(super) fn import(&mut self, import: &ImportDeclaration<'_>) {
        let source = import.source.value.as_str();
        let node = source.starts_with("node:") || NODE_MODULES.contains(&source);
        for specifier in import.specifiers.iter().flatten() {
            self.declare_class(&specifier.local().name);
            // `Repository<User>` from TypeORM is a class of its own.
            if ["typeorm", "mongoose"].contains(&source) {
                self.use_value(&specifier.local().name);
            }
            let namespace = matches!(
                specifier,
                ImportDeclarationSpecifier::ImportNamespaceSpecifier(_)
            );
            let held = self
                .held
                .entry(specifier.local().name.to_string())
                .or_default();
            held.placed += 1;
            held.plain |= node || namespace;
            held.unknown |= !node && !namespace;
            held.untyped |= !node && !namespace;
        }
    }

    /// Reads `{ providers: [Repo] }` and `{ provide: Repo, useClass: Fake }`.
    pub(super) fn provide(&mut self, provider: &ObjectExpression<'_>) {
        if let Some(Expression::ArrayExpression(providers)) = property_value(provider, "providers")
        {
            for provider in &providers.elements {
                if let ArrayExpressionElement::Identifier(class) = provider {
                    self.listed.insert(class.name.to_string());
                }
            }
        }
        let Some(Expression::Identifier(class)) = property_value(provider, "provide") else {
            return;
        };
        self.give_for(&class.name, given_by_provider(provider));
    }

    /// Reads `.overrideProvider(Repo).useValue(repo)` and Angular's
    /// `.overrideProvider(Repo, { useValue: repo })`.
    pub(super) fn override_provider(&mut self, call: &CallExpression<'_>) {
        let Expression::StaticMemberExpression(given) = &call.callee else {
            return;
        };
        if given.property.name == "overrideProvider"
            && let [Argument::Identifier(class), provider] = &call.arguments[..]
        {
            let given = match provider {
                Argument::ObjectExpression(provider) => given_by_provider(provider),
                _ => Some(Provided::Unread),
            };
            self.give_for(&class.name, given);
            return;
        }
        let Expression::CallExpression(overridden) = &given.object else {
            return;
        };
        let Expression::StaticMemberExpression(callee) = &overridden.callee else {
            return;
        };
        let Some(Argument::Identifier(class)) = overridden.arguments.first() else {
            return;
        };
        if callee.property.name != "overrideProvider" {
            return;
        }
        let value = call.arguments.first().and_then(Argument::as_expression);
        let given = match (given.property.name.as_str(), value) {
            ("useClass", Some(class)) => given_class(class.get_inner_expression()),
            ("useValue", Some(value)) => given_value(value.get_inner_expression()),
            _ => Some(Provided::Unread),
        };
        self.give_for(&class.name, given);
    }

    fn give_for(&mut self, class: &str, given: Option<Provided>) {
        self.listed.insert(class.to_string());
        if let Some(given) = given {
            self.provided
                .entry(class.to_string())
                .or_default()
                .push(given);
        }
    }

    /// `target = ..`, also as part of a pattern or loop, which places nothing.
    pub(super) fn write(&mut self, name: &str) {
        *self.bindings.entry(name.to_string()).or_default() += 1;
    }

    /// `classes` with what the testing module gives in their place.
    fn with_provided(&self, classes: BTreeSet<String>) -> Option<BTreeSet<String>> {
        let mut all = classes.clone();
        for given in classes
            .iter()
            .filter_map(|class| self.provided.get(class))
            .flatten()
        {
            match given {
                Provided::Class(class) => {
                    all.insert(class.clone());
                }
                Provided::Variable(name) => all.extend(self.held_classes(name)?),
                Provided::Unread => return None,
            }
        }
        Some(all)
    }

    /// The file names it where only a value can stand.
    pub(super) fn use_value(&mut self, name: &str) {
        if is_class_name(name) && !self.values.contains(name) {
            self.values.insert(name.to_string());
        }
    }

    /// The classes that `target` may be an instance or the prototype of. Empty
    /// when it is an instance of none, `None` when it may be one of any. A
    /// member of a `Users` (`users.repo`) is named `.Users`.
    pub(super) fn classes(&self, target: &Target) -> Option<BTreeSet<String>> {
        let classes = match target {
            Target::Unread => return None,
            Target::Prototype(class) => BTreeSet::from([class.clone()]),
            Target::Name(name) if !self.bindings.contains_key(name) => {
                return GLOBAL_OBJECTS.contains(&name.as_str()).then(BTreeSet::new);
            }
            Target::Name(name) | Target::MemberOf(name) => {
                self.with_provided(self.held_classes(name)?)?
            }
        };
        // `const Alias = Cart` or a parameter `C` names a class that is not
        // read here.
        let unread = |class: &String| self.bindings.get(class) != self.class_bindings.get(class);
        if classes.iter().any(unread) {
            return None;
        }
        match target {
            // A plain object may hold the instance under test.
            Target::MemberOf(_) if classes.is_empty() => None,
            Target::MemberOf(_) => Some(classes.iter().map(|class| format!(".{class}")).collect()),
            _ => Some(classes),
        }
    }

    fn held_classes(&self, name: &str) -> Option<BTreeSet<String>> {
        let (classes, placed) = self.held_classes_within(name, 4)?;
        placed.then_some(classes)
    }

    /// The classes the file names for `name`, and whether they are all it may
    /// hold. `hops` bounds a chain of variables: `target = users`.
    fn held_classes_within(&self, name: &str, hops: usize) -> Option<(BTreeSet<String>, bool)> {
        let held = self.held.get(name)?;
        let mut classes: BTreeSet<String> = held.classes.union(&held.types).cloned().collect();
        let mut known = !held.unknown;
        for given in &held.given {
            match self.held_classes_within(given, hops.checked_sub(1)?) {
                Some((more, placed)) => {
                    classes.extend(more);
                    known &= placed;
                }
                None => known = false,
            }
        }
        // The owner may implement the interface a variable is declared as, so
        // the type alone places a value only when it is a class.
        let declared = !held.untyped
            && !held.declared.is_empty()
            && held.declared.iter().all(|name| self.values.contains(name));
        let valued = held.plain || !held.classes.is_empty() || !held.given.is_empty();
        // A provider in another file may give the object under test for `Repo`.
        let placed = Some(&held.placed) == self.bindings.get(name)
            && held.injected.is_subset(&self.listed)
            && (declared || known && valued);
        Some((classes, placed))
    }
}

/// `const repo = new Repo()` or `const repo = { .. }`.
fn shows_fixed_value(declarator: &VariableDeclarator<'_>) -> bool {
    let mut held = Held::default();
    if let Some(value) = &declarator.init {
        held.give(value);
    }
    declarator.kind.is_const()
        && !held.unknown
        && held.given.is_empty()
        && (held.plain || !held.classes.is_empty())
}

fn property_value<'b, 'a>(
    object: &'b ObjectExpression<'a>,
    key: &str,
) -> Option<&'b Expression<'a>> {
    object.properties.iter().find_map(|property| {
        let ObjectPropertyKind::ObjectProperty(property) = property else {
            return None;
        };
        (property.key.static_name()? == key).then(|| property.value.get_inner_expression())
    })
}

/// What `{ useClass: Fake }` or `{ useValue: repo }` gives, `None` as for
/// `given_value`.
fn given_by_provider(provider: &ObjectExpression<'_>) -> Option<Provided> {
    let spread = |property: &ObjectPropertyKind<'_>| {
        matches!(property, ObjectPropertyKind::SpreadProperty(_))
    };
    if provider.properties.iter().any(spread) || property_value(provider, "useFactory").is_some() {
        return Some(Provided::Unread);
    }
    property_value(provider, "useClass")
        .or_else(|| property_value(provider, "useExisting"))
        .map(given_class)
        .or_else(|| property_value(provider, "useValue").map(given_value))
        .unwrap_or(Some(Provided::Unread))
}

fn given_class(class: &Expression<'_>) -> Option<Provided> {
    Some(match class {
        Expression::Identifier(class) => Provided::Class(class.name.to_string()),
        _ => Provided::Unread,
    })
}

/// `None` for a literal or a library's repository, which is of no class.
fn given_value(value: &Expression<'_>) -> Option<Provided> {
    match value {
        Expression::ObjectExpression(_) => None,
        Expression::Identifier(name) => Some(Provided::Variable(name.name.to_string())),
        value => match instance_of(value) {
            Some(Instance::Of(class) | Instance::Injected(class)) => Some(Provided::Class(class)),
            Some(Instance::OfALibrary) => None,
            None => Some(Provided::Unread),
        },
    }
}

/// The object that a spy or a read of a member names.
#[derive(Clone)]
pub(super) enum Target {
    Name(String),
    /// `Cart.prototype`
    Prototype(String),
    /// `users.repo`, `users['repo']`
    MemberOf(String),
    Unread,
}

/// `users.__proto__` is no object of its own.
fn reaches_the_class(member: &str) -> bool {
    matches!(member, "constructor" | "prototype" | "__proto__")
}

impl Target {
    pub(super) fn of(target: &Expression<'_>) -> Self {
        let holder = match target.get_inner_expression() {
            Expression::Identifier(name) => return Self::Name(name.name.to_string()),
            Expression::StaticMemberExpression(member) => match &member.object {
                Expression::Identifier(class) if member.property.name == "prototype" => {
                    return Self::Prototype(class.name.to_string());
                }
                _ if reaches_the_class(&member.property.name) => return Self::Unread,
                holder => holder,
            },
            Expression::ComputedMemberExpression(member)
                if matches!(
                    &member.expression,
                    Expression::StringLiteral(key) if !reaches_the_class(&key.value)
                ) =>
            {
                &member.object
            }
            _ => return Self::Unread,
        };
        match holder.get_inner_expression() {
            Expression::Identifier(name) => Self::MemberOf(name.name.to_string()),
            _ => Self::Unread,
        }
    }
}

impl Held {
    fn give(&mut self, value: &Expression<'_>) {
        match value.get_inner_expression() {
            Expression::ObjectExpression(_) => self.plain = true,
            Expression::NullLiteral(_) => {}
            Expression::Identifier(name) if name.name == "undefined" => {}
            Expression::Identifier(name) => {
                self.given.insert(name.name.to_string());
            }
            value => match instance_of(value) {
                Some(Instance::Of(class)) => {
                    self.classes.insert(class);
                }
                Some(Instance::Injected(class)) => {
                    self.injected.insert(class.clone());
                    self.classes.insert(class);
                }
                Some(Instance::OfALibrary) => self.plain = true,
                None => self.unknown = true,
            },
        }
    }
}

enum Instance {
    Of(String),
    /// What an injector gives for the class.
    Injected(String),
    /// A TypeORM or Mongoose repository.
    OfALibrary,
}

/// `Repo` for `new Repo(..)` and `(await) module.get(Repo)`.
fn instance_of(value: &Expression<'_>) -> Option<Instance> {
    match value {
        Expression::AwaitExpression(value) => instance_of(value.argument.get_inner_expression()),
        // A proxy hands a spy on to the object behind it.
        Expression::NewExpression(new) => match &new.callee {
            Expression::Identifier(class) if class.name != "Proxy" => {
                Some(Instance::Of(class.name.to_string()))
            }
            _ => None,
        },
        Expression::CallExpression(call) => {
            let callee = match &call.callee {
                Expression::StaticMemberExpression(callee) => callee,
                Expression::Identifier(maker) if MOCK_MAKERS.contains(&maker.name.as_str()) => {
                    return mocked_type(call).map(Instance::Of);
                }
                _ => return None,
            };
            if LIBRARY_GETTERS.contains(&callee.property.name.as_str()) {
                return Some(Instance::OfALibrary);
            }
            if !INSTANCE_GETTERS.contains(&callee.property.name.as_str()) {
                return None;
            }
            match call.arguments.first()?.as_expression()? {
                Expression::Identifier(class) if is_class_name(&class.name) => {
                    Some(Instance::Injected(class.name.to_string()))
                }
                Expression::CallExpression(token) => match &token.callee {
                    Expression::Identifier(name)
                        if matches!(name.name.as_str(), "getRepositoryToken" | "getModelToken") =>
                    {
                        Some(Instance::OfALibrary)
                    }
                    _ => None,
                },
                _ => None,
            }
        }
        _ => None,
    }
}

/// `Repo` for `createMock<Repo>()`.
fn mocked_type(call: &CallExpression<'_>) -> Option<String> {
    let [TSType::TSTypeReference(named)] = call.type_arguments.as_ref()?.params.as_slice() else {
        return None;
    };
    match &named.type_name {
        TSTypeName::IdentifierReference(name) => Some(name.name.to_string()),
        _ => None,
    }
}

/// `Repo`, not `repo` and not the token `REPO`.
fn is_class_name(name: &str) -> bool {
    name.starts_with(char::is_uppercase) && name.contains(char::is_lowercase)
}

/// Types that stand for the type they are given.
const TYPE_WRAPPERS: [&str; 9] = [
    "Mocked",
    "MockedObject",
    "MockedObjectDeep",
    "MockedClass",
    "DeepMocked",
    "DeepMockProxy",
    "MockProxy",
    "Partial",
    "SinonStubbedInstance",
];

/// The types a value of `declared` has, without what they are given:
/// `IStore` for `IStore<Item> | undefined`. A type with no name is `""`.
fn declared_types(declared: &TSType<'_>, names: &mut Vec<String>) {
    match declared {
        TSType::TSUnionType(union) => {
            for member in &union.types {
                declared_types(member, names);
            }
        }
        TSType::TSParenthesizedType(inner) => declared_types(&inner.type_annotation, names),
        // A part of an intersection names the value as well as the whole.
        TSType::TSIntersectionType(parts) => {
            if let Some(first) = parts.types.first() {
                declared_types(first, names);
            }
        }
        TSType::TSUndefinedKeyword(_) | TSType::TSNullKeyword(_) => {}
        TSType::TSTypeReference(named) => {
            let name = match &named.type_name {
                TSTypeName::IdentifierReference(name) => name.name.as_str(),
                TSTypeName::QualifiedName(name) => name.right.name.as_str(),
                TSTypeName::ThisExpression(_) => "",
            };
            match named.type_arguments.as_ref().map(|given| &given.params[..]) {
                Some([inner, ..]) if TYPE_WRAPPERS.contains(&name) => {
                    declared_types(inner, names);
                }
                _ => names.push(name.to_string()),
            }
        }
        _ => names.push(String::new()),
    }
}

/// Every type name in the annotation: `jest`, `Mocked` and `Repo` for
/// `jest.Mocked<Repo>`. `None` when it names none or reads a value's type.
fn named_types(annotation: &TSTypeAnnotation<'_>) -> Option<BTreeSet<String>> {
    #[derive(Default)]
    struct Names {
        found: BTreeSet<String>,
        of_a_value: bool,
    }
    impl<'a> Visit<'a> for Names {
        fn visit_ts_type_name(&mut self, name: &TSTypeName<'a>) {
            match name {
                TSTypeName::IdentifierReference(name) => {
                    self.found.insert(name.name.to_string());
                }
                TSTypeName::QualifiedName(name) => {
                    self.found.insert(name.right.name.to_string());
                }
                TSTypeName::ThisExpression(_) => {}
            }
            walk::walk_ts_type_name(self, name);
        }

        fn visit_ts_type_query(&mut self, _: &TSTypeQuery<'a>) {
            self.of_a_value = true;
        }
    }
    let mut names = Names::default();
    names.visit_ts_type_annotation(annotation);
    (!names.of_a_value && !names.found.is_empty()).then_some(names.found)
}
