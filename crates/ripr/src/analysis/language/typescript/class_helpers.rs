//! Receivers a test takes from a helper of its own file (#22417).
//!
//! ```ts
//! function setup() {
//!   const users = new Users(repo);
//!   return { users, repo };
//! }
//! it('saves', () => {
//!   const { users } = setup();
//!   expect(users.save(1)).toBe(true);
//! });
//! ```
//!
//! `users` is the `Users` that `setup` built, like `const users = new
//! Users(repo)` in the test. The reading is syntax-only and fail-closed. A
//! helper counts when:
//!
//! - it is a top-level function of the test file, or a top-level `const` that
//!   holds one, whose name the file binds once and never writes;
//! - its only `return` is its last statement (or it is an arrow with an
//!   expression body), so every call that comes back gives that value;
//! - it returns `new X(..)`, a `const` its own body builds that way, or an
//!   object literal with such a value under a plain key. A later spread or a
//!   second property of that key refuses the key;
//! - its body uses that `const` only to read a member (`users.x`, `users.x(..)`)
//!   and to return it, so nothing there replaces a method;
//! - the file binds `X` at most once (its import) and never writes it.
//!
//! The call is `helper(..)`, with `await` when the helper is `async`. Whether
//! the test's name for the instance is bound once and never written is the
//! caller's check, as for a testing module.

use super::*;
use oxc_ast::ast::{
    Function, FunctionBody, ObjectExpression, ObjectPropertyKind, Program, PropertyKind,
};
use oxc_ast_visit::Visit;
use oxc_syntax::scope::ScopeFlags;
use std::collections::{HashMap, HashSet};

/// What a call of a helper gives.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Product {
    /// An instance of this class.
    Class(String),
    /// An object with an instance of a class under each of these keys.
    Object(Vec<(String, String)>),
}

#[derive(Clone, Debug)]
struct Helper {
    asynchronous: bool,
    product: Product,
    /// Offsets of the names that belong to the helper alone.
    own_names: Vec<usize>,
}

/// The helpers of one test file, by name.
#[derive(Clone, Debug, Default)]
pub(super) struct ClassHelpers(HashMap<String, Helper>);

impl ClassHelpers {
    pub(super) fn of_program(program: &Program<'_>) -> Self {
        let mut helpers = HashMap::new();
        for statement in &program.body {
            let declaration = match statement {
                Statement::ExportNamedDeclaration(export) => export.declaration.as_ref(),
                other => other.as_declaration(),
            };
            match declaration {
                Some(Declaration::FunctionDeclaration(function)) => {
                    if let (Some(id), Some(helper)) = (&function.id, function_helper(function)) {
                        helpers.insert(id.name.to_string(), helper);
                    }
                }
                Some(Declaration::VariableDeclaration(declaration))
                    if declaration.kind.is_const() =>
                {
                    for declarator in &declaration.declarations {
                        if let BindingPattern::BindingIdentifier(id) = &declarator.id
                            && let Some(init) = &declarator.init
                            && let Some(helper) = value_helper(init)
                        {
                            helpers.insert(id.name.to_string(), helper);
                        }
                    }
                }
                _ => {}
            }
        }
        if helpers.is_empty() {
            return Self::default();
        }
        let mut names = Names::default();
        names.visit_program(program);
        // `new shop.Users()` is as good as the name `shop`.
        let one_class = |class: &str| {
            let root = class.split('.').next().unwrap_or(class);
            names.bound.get(root).copied().unwrap_or(0) <= 1 && !names.written.contains(root)
        };
        helpers.retain(|name, helper| {
            if names.bound.get(name.as_str()) != Some(&1) || names.written.contains(name.as_str()) {
                return false;
            }
            match &mut helper.product {
                Product::Class(class) => one_class(class),
                Product::Object(keys) => {
                    keys.retain(|(_, class)| one_class(class));
                    !keys.is_empty()
                }
            }
        });
        Self(helpers)
    }

    /// The class of the instance that `expression`, a call of a helper, gives.
    pub(super) fn instance(&self, expression: &Expression<'_>) -> Option<String> {
        match self.product(expression)? {
            Product::Class(class) => Some(class.clone()),
            Product::Object(_) => None,
        }
    }

    /// The names that `declarator` takes out of a helper's object, as in
    /// `const { users, repo: store } = setup()`, each with its class and the
    /// offset of the name.
    pub(super) fn destructured(
        &self,
        declarator: &oxc_ast::ast::VariableDeclarator<'_>,
    ) -> Vec<(String, String, usize)> {
        let (BindingPattern::ObjectPattern(pattern), Some(init)) =
            (&declarator.id, &declarator.init)
        else {
            return Vec::new();
        };
        let Some(Product::Object(keys)) = self.product(init) else {
            return Vec::new();
        };
        pattern
            .properties
            .iter()
            .filter(|property| !property.computed)
            .filter_map(|property| {
                let key = property.key.static_name()?;
                // A default value stands in only for `undefined`, but it is
                // another object.
                let BindingPattern::BindingIdentifier(local) = &property.value else {
                    return None;
                };
                let (_, class) = keys.iter().find(|(name, _)| *name == key)?;
                Some((
                    local.name.to_string(),
                    class.clone(),
                    local.span.start as usize,
                ))
            })
            .collect()
    }

    /// Where the helpers write names of their own: the `const` that holds the
    /// instance, and that name or its key in what they return. A test's
    /// variable of the same name is another one, so these rebind nothing. Any
    /// other use in a helper, such as `users.save = fake`, is not listed.
    pub(super) fn own_names(&self) -> impl Iterator<Item = usize> + '_ {
        self.0
            .values()
            .flat_map(|helper| helper.own_names.iter().copied())
    }

    fn product(&self, expression: &Expression<'_>) -> Option<&Product> {
        if self.0.is_empty() {
            return None;
        }
        let (expression, awaited) = match expression.without_parentheses() {
            Expression::AwaitExpression(awaited) => (awaited.argument.without_parentheses(), true),
            other => (other, false),
        };
        let Expression::CallExpression(call) = expression else {
            return None;
        };
        let Expression::Identifier(callee) = &call.callee else {
            return None;
        };
        let helper = self.0.get(callee.name.as_str())?;
        (!call.optional && (awaited || !helper.asynchronous)).then_some(&helper.product)
    }
}

fn value_helper(value: &Expression<'_>) -> Option<Helper> {
    match value.without_parentheses() {
        Expression::FunctionExpression(function) => function_helper(function),
        Expression::ArrowFunctionExpression(arrow) => {
            let mut own_names = Vec::new();
            let product = if arrow.expression {
                let [Statement::ExpressionStatement(only)] = arrow.body.statements.as_slice()
                else {
                    return None;
                };
                product_of(&only.expression, &HashMap::new(), &mut own_names)
            } else {
                body_product(&arrow.body, &mut own_names)
            };
            product.map(|product| Helper {
                asynchronous: arrow.r#async,
                product,
                own_names,
            })
        }
        _ => None,
    }
}

fn function_helper(function: &Function<'_>) -> Option<Helper> {
    if function.generator || function.declare {
        return None;
    }
    let mut own_names = Vec::new();
    Some(Helper {
        asynchronous: function.r#async,
        product: body_product(function.body.as_ref()?, &mut own_names)?,
        own_names,
    })
}

fn body_product(body: &FunctionBody<'_>, own_names: &mut Vec<usize>) -> Option<Product> {
    let (last, before) = body.statements.split_last()?;
    let Statement::ReturnStatement(returned) = last else {
        return None;
    };
    let mut returns = Returns(false);
    let mut built = HashMap::new();
    let mut declared = Vec::new();
    for statement in before {
        returns.visit_statement(statement);
        if let Statement::VariableDeclaration(declaration) = statement
            && declaration.kind.is_const()
        {
            for declarator in &declaration.declarations {
                if let BindingPattern::BindingIdentifier(id) = &declarator.id
                    && let Some(class) = declarator.init.as_ref().and_then(constructed_class)
                {
                    built.insert(id.name.as_str(), class);
                    declared.push((id.name.as_str(), id.span.start as usize));
                }
            }
        }
    }
    if returns.0 {
        return None;
    }
    let returned = returned.argument.as_ref()?;
    let mut given = Vec::new();
    product_of(returned, &built, &mut given)?;
    let mut uses = OtherUses {
        given: &given,
        names: HashSet::new(),
    };
    uses.visit_function_body(body);
    let handed_on = uses.names;
    built.retain(|name, _| !handed_on.contains(name));
    own_names.extend(
        declared
            .iter()
            .filter(|(name, _)| built.contains_key(name))
            .map(|(_, at)| *at),
    );
    product_of(returned, &built, own_names)
}

/// The names a helper uses for anything but reading a member (`users.x`,
/// `users.x(..)`) or giving the value back. Such a use can replace a method:
/// `users['save'] = fake`, `Object.defineProperty(users, 'save', ..)`.
struct OtherUses<'a, 'b> {
    /// Offsets of the names in the returned value that ripr read.
    given: &'b [usize],
    names: HashSet<&'a str>,
}

impl<'a> OtherUses<'a, '_> {
    fn root(&mut self, target: &Expression<'a>) {
        if let Expression::Identifier(name) = target.without_parentheses() {
            self.names.insert(name.name.as_str());
        }
    }
}

impl<'a> Visit<'a> for OtherUses<'a, '_> {
    fn visit_identifier_reference(&mut self, name: &oxc_ast::ast::IdentifierReference<'a>) {
        if !self.given.contains(&(name.span.start as usize)) {
            self.names.insert(name.name.as_str());
        }
    }

    fn visit_static_member_expression(
        &mut self,
        member: &oxc_ast::ast::StaticMemberExpression<'a>,
    ) {
        if !matches!(&member.object, Expression::Identifier(_)) {
            oxc_ast_visit::walk::walk_static_member_expression(self, member);
        }
    }

    fn visit_simple_assignment_target(
        &mut self,
        target: &oxc_ast::ast::SimpleAssignmentTarget<'a>,
    ) {
        if let oxc_ast::ast::SimpleAssignmentTarget::StaticMemberExpression(member) = target {
            self.root(&member.object);
        }
        oxc_ast_visit::walk::walk_simple_assignment_target(self, target);
    }

    fn visit_unary_expression(&mut self, unary: &oxc_ast::ast::UnaryExpression<'a>) {
        if unary.operator == oxc_syntax::operator::UnaryOperator::Delete
            && let Expression::StaticMemberExpression(member) = &unary.argument
        {
            self.root(&member.object);
        }
        oxc_ast_visit::walk::walk_unary_expression(self, unary);
    }
}

fn product_of(
    value: &Expression<'_>,
    built: &HashMap<&str, String>,
    own_names: &mut Vec<usize>,
) -> Option<Product> {
    let value = value.without_parentheses();
    if let Expression::ObjectExpression(object) = value {
        let keys = object_keys(object, built, own_names);
        return (!keys.is_empty()).then_some(Product::Object(keys));
    }
    let class = instance_class(value, built)?;
    own_names.push(value.span().start as usize);
    Some(Product::Class(class))
}

fn instance_class(value: &Expression<'_>, built: &HashMap<&str, String>) -> Option<String> {
    match value.without_parentheses() {
        Expression::Identifier(name) => built.get(name.name.as_str()).cloned(),
        other => constructed_class(other),
    }
}

fn object_keys(
    object: &ObjectExpression<'_>,
    built: &HashMap<&str, String>,
    own_names: &mut Vec<usize>,
) -> Vec<(String, String)> {
    let mut keys: Vec<(String, String)> = Vec::new();
    for property in &object.properties {
        // A spread or a computed key may put another value under any key.
        let ObjectPropertyKind::ObjectProperty(property) = property else {
            keys.clear();
            continue;
        };
        let Some(key) = property.key.static_name().filter(|_| !property.computed) else {
            keys.clear();
            continue;
        };
        keys.retain(|(name, _)| *name != key);
        if property.kind == PropertyKind::Init
            && !property.method
            && let Some(class) = instance_class(&property.value, built)
        {
            keys.push((key.to_string(), class));
            own_names.push(property.key.span().start as usize);
            own_names.push(property.value.span().start as usize);
        }
    }
    keys
}

/// `Users` for `new Users(..)`, `shop.Users` for `new shop.Users(..)`.
fn constructed_class(value: &Expression<'_>) -> Option<String> {
    match super::tests_extract::constructed_value(value) {
        super::tests_extract::ScopeValue::Constructed(class) => Some(class),
        _ => None,
    }
}

/// Whether a `return` of the function itself is met.
struct Returns(bool);

impl<'a> Visit<'a> for Returns {
    fn visit_return_statement(&mut self, _: &oxc_ast::ast::ReturnStatement<'a>) {
        self.0 = true;
    }

    fn visit_function(&mut self, _: &Function<'a>, _: ScopeFlags) {}

    fn visit_arrow_function_expression(&mut self, _: &oxc_ast::ast::ArrowFunctionExpression<'a>) {}
}

/// How often the file binds each name, and the names it writes.
#[derive(Default)]
struct Names<'a> {
    bound: HashMap<&'a str, usize>,
    written: HashSet<&'a str>,
}

impl<'a> Visit<'a> for Names<'a> {
    fn visit_binding_identifier(&mut self, id: &oxc_ast::ast::BindingIdentifier<'a>) {
        *self.bound.entry(id.name.as_str()).or_default() += 1;
    }

    fn visit_simple_assignment_target(
        &mut self,
        target: &oxc_ast::ast::SimpleAssignmentTarget<'a>,
    ) {
        if let Some(name) = target.get_identifier_name() {
            self.written.insert(name);
        }
        oxc_ast_visit::walk::walk_simple_assignment_target(self, target);
    }

    // `({ setup } = other)` writes the name through a shorthand target.
    fn visit_assignment_target_property_identifier(
        &mut self,
        target: &oxc_ast::ast::AssignmentTargetPropertyIdentifier<'a>,
    ) {
        self.written.insert(target.binding.name.as_str());
        oxc_ast_visit::walk::walk_assignment_target_property_identifier(self, target);
    }
}
