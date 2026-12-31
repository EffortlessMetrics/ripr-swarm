//! Angular `TestBed` receivers (#22401).
//!
//! The tests Angular's own generator writes take the class under test from
//! `TestBed` rather than `new`:
//!
//! ```ts
//! beforeEach(() => {
//!   TestBed.configureTestingModule({ providers: [Users] });
//!   users = TestBed.inject(Users);
//! });
//! beforeEach(() => {
//!   fixture = TestBed.createComponent(Cart);
//!   component = fixture.componentInstance;
//! });
//! ```
//!
//! `createComponent(X)` makes an `X`, unless ng-mocks' `MockBuilder` put a mock
//! in its place, so a file that calls it is not read. `inject(X)` gives an `X` unless a
//! provider replaces it, and the setup may stand in any hook of the file, so
//! [`ModuleSetups`] reads the whole file once, and `inject(X)` is refused when:
//!
//! - `X` is a provider token (`provide: X`), is handed to a call that may make
//!   it one (`overrideProvider(X, ..)`, `MockProviders(Repo, X)`), or is given
//!   another name (`const TOKEN = X`);
//! - a `provide` token is a loop variable, a parameter or a name taken out of a
//!   pattern;
//! - a `provide` token is not written out ([`shows_its_token`]);
//! - an `overrideProvider` token is not a name the file imports, as in a loop;
//! - the file does not show what it provides: a `configureTestingModule`
//!   argument or provider list that is not written out, or an entry that is
//!   neither a class, an object with its `provide` key, nor a call of a known
//!   library's function (`provideHttpClient()`).
//!
//! Whether a bare imported name is a class is read from its spelling:
//! `UsersMockProvider` and `MOCKS` are not ([`names_a_class`]). A replacement made by an imported
//! module, by a function of another file that the setup calls, or by a global
//! setup file is out of sight.

use super::nest_testing_module::member_call;
use super::*;
use oxc_ast::ast::{
    ArrayExpressionElement, AssignmentExpression, BindingIdentifier, CallExpression, Class,
    IdentifierReference, ImportDeclaration, ObjectProperty, Program, StaticMemberExpression,
    VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use std::collections::{HashMap, HashSet};

/// Calls that take a class and do not decide what an injector gives for it.
const READS_OF_A_CLASS: &[&str] = &[
    "inject",
    "get",
    "resolve",
    "createComponent",
    "describe",
    "expect",
    "toBe",
    "toBeInstanceOf",
    "any",
    "directive",
    "overrideComponent",
    "overrideTemplate",
];

/// Packages whose provider functions provide only their own classes and those
/// they are handed.
const PROVIDER_LIBRARIES: &[&str] = &["@angular/", "@ngrx/", "@ngneat/", "@ngx-translate/"];

/// What a test file's setup says about the classes its testing modules give.
#[derive(Debug, Default)]
pub(crate) struct ModuleSetups {
    pub(super) nest: bool,
    pub(super) angular: bool,
    /// A provider the file does not show.
    hidden: bool,
    /// ng-mocks' `MockBuilder` mocks whole modules.
    mock_builder: bool,
    /// Names that are, or may be, provider tokens.
    replaced: HashSet<String>,
    /// Names whose value the file gives to another name.
    renamed: HashSet<String>,
    /// Functions of the file that build a class (#22417).
    pub(super) helpers: super::class_helpers::ClassHelpers,
}

impl ModuleSetups {
    pub(super) fn of_program(program: &Program<'_>, imports: &[TypeScriptImport]) -> Self {
        let from = |package: &str| imports.iter().any(|import| import.source == package);
        let nest = from("@nestjs/testing");
        let angular = from("@angular/core/testing");
        let helpers = super::class_helpers::ClassHelpers::of_program(program);
        if !nest && !angular {
            return Self {
                helpers,
                ..Self::default()
            };
        }
        let mut reader = Reader {
            imports,
            listed: Vec::new(),
            tokens: Vec::new(),
            bound: HashMap::new(),
            valued: HashMap::new(),
            setups: Self {
                nest,
                angular,
                helpers,
                ..Self::default()
            },
        };
        reader.visit_program(program);
        reader.setups.hidden |= reader
            .listed
            .iter()
            .any(|name| reader.is_bound(name) || !names_a_class(name))
            || reader.tokens.iter().any(|token| !reader.is_known(token));
        reader.setups.angular &= !reader.is_bound("TestBed");
        reader.setups
    }

    /// `true` when the file gives `class` no second name that a provider token
    /// could use.
    pub(super) fn known_by_one_name(&self, class: &str) -> bool {
        !self.renamed.contains(class)
    }

    /// `true` when `createComponent(X)` makes an `X`.
    pub(super) fn creates_components(&self) -> bool {
        self.angular && !self.mock_builder && !self.replaced.contains("TestBed")
    }

    fn injects(&self, class: &str) -> bool {
        self.creates_components()
            && !self.hidden
            && self.known_by_one_name(class)
            && !self.replaced.contains(class)
    }
}

struct Reader<'i> {
    imports: &'i [TypeScriptImport],
    /// Bare names in provider lists.
    listed: Vec<String>,
    /// Bare names that stand as a `provide` token.
    tokens: Vec<String>,
    /// How often the file binds each name other than by an import or a class:
    /// a variable at any depth of a pattern, a parameter, a function.
    bound: HashMap<String, i32>,
    /// How many of those bindings are a declaration with a value the reader sees.
    valued: HashMap<String, i32>,
    setups: ModuleSetups,
}

impl Reader<'_> {
    fn is_bound(&self, name: &str) -> bool {
        self.bound.get(name).is_some_and(|count| *count > 0)
    }

    /// `true` when the file shows what a token's name stands for. A loop
    /// variable, a parameter or a name taken out of a pattern may be any class.
    fn is_known(&self, token: &str) -> bool {
        self.bound.get(token).copied().unwrap_or(0) <= self.valued.get(token).copied().unwrap_or(0)
    }

    /// Notes the class that `value` gives a second name. A list of classes is
    /// no name of one.
    fn rename(&mut self, value: &Expression<'_>) {
        if !matches!(
            value.get_inner_expression(),
            Expression::ArrayExpression(_) | Expression::ArrowFunctionExpression(_)
        ) {
            direct_names(value, &mut self.setups.renamed);
        }
    }

    fn is_shown(&mut self, entry: &ArrayExpressionElement<'_>) -> bool {
        match entry {
            ArrayExpressionElement::Elision(_) => true,
            ArrayExpressionElement::Identifier(name) => {
                self.listed.push(name.name.to_string());
                true
            }
            ArrayExpressionElement::ObjectExpression(provider) => {
                provider.properties.iter().any(|property| {
                    matches!(property, ObjectPropertyKind::ObjectProperty(property)
                        if property.key.static_name().is_some_and(|key| key == "provide"))
                }) && !has_spread(provider)
            }
            ArrayExpressionElement::CallExpression(call) => {
                matches!(&call.callee, Expression::Identifier(callee)
                if self.imports.iter().any(|import| {
                    import.local == callee.name.as_str()
                        && (import.source == "ng-mocks"
                            || PROVIDER_LIBRARIES
                                .iter()
                                .any(|library| import.source.starts_with(library)))
                }))
            }
            _ => false,
        }
    }
}

impl<'a> Visit<'a> for Reader<'_> {
    // Its local names are in `imports`.
    fn visit_import_declaration(&mut self, _: &ImportDeclaration<'a>) {}

    // Any use of `MockBuilder`, under any name, may be the call.
    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        let name = name.name.as_str();
        self.setups.mock_builder |= name == "MockBuilder"
            || self.imports.iter().any(|import| {
                import.local == name && import.imported.as_deref() == Some("MockBuilder")
            });
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        self.setups.mock_builder |= member.property.name == "MockBuilder";
        walk::walk_static_member_expression(self, member);
    }

    fn visit_binding_identifier(&mut self, name: &BindingIdentifier<'a>) {
        *self.bound.entry(name.name.to_string()).or_default() += 1;
    }

    fn visit_class(&mut self, class: &Class<'a>) {
        if let Some(name) = &class.id {
            *self.bound.entry(name.name.to_string()).or_default() -= 1;
        }
        walk::walk_class(self, class);
    }

    fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
        match property.key.static_name().as_deref() {
            // A computed key may be `provide`.
            None => direct_names(&property.value, &mut self.setups.replaced),
            Some("provide") => {
                self.setups.hidden |= property.shorthand;
                self.setups.hidden |= !shows_its_token(&property.value);
                let mut tokens = HashSet::new();
                direct_names(&property.value, &mut tokens);
                if let Expression::CallExpression(call) = property.value.get_inner_expression() {
                    for argument in &call.arguments {
                        if let Some(argument) = argument.as_expression() {
                            direct_names(argument, &mut tokens);
                        }
                    }
                }
                self.tokens.extend(tokens.iter().cloned());
                self.setups.replaced.extend(tokens);
                // `import * as module`, `provide: module.Users`
                if let Expression::StaticMemberExpression(member) =
                    property.value.get_inner_expression()
                {
                    self.setups
                        .replaced
                        .insert(member.property.name.to_string());
                }
            }
            Some("providers" | "viewProviders") => {
                let shown = match property.value.get_inner_expression() {
                    Expression::ArrayExpression(entries) => {
                        entries.elements.iter().all(|entry| self.is_shown(entry))
                    }
                    _ => false,
                };
                self.setups.hidden |= !shown;
            }
            Some(_) => {}
        }
        walk::walk_object_property(self, property);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let callee = match call.callee.get_inner_expression() {
            // `import { replace as inject }` is no `inject`.
            Expression::Identifier(name)
                if self.imports.iter().any(|import| {
                    import.local == name.name.as_str()
                        && import.imported.as_deref() != Some(name.name.as_str())
                }) =>
            {
                ""
            }
            Expression::Identifier(name) => name.name.as_str(),
            Expression::StaticMemberExpression(member) => member.property.name.as_str(),
            _ => "",
        };
        if callee == "configureTestingModule" {
            self.setups.hidden |= match call.arguments.as_slice() {
                [] => false,
                [Argument::ObjectExpression(metadata)] => has_spread(metadata),
                _ => true,
            };
        } else if !READS_OF_A_CLASS.contains(&callee) {
            self.setups.hidden |= callee == "overrideProvider"
                && !matches!(call.arguments.first(), Some(Argument::Identifier(token))
                    if self.imports.iter().any(|import| import.local == token.name.as_str()));
            for argument in &call.arguments {
                if let Some(argument) = argument.as_expression() {
                    direct_names(argument, &mut self.setups.replaced);
                }
            }
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if let Some(init) = &declarator.init {
            self.rename(init);
            if let BindingPattern::BindingIdentifier(name) = &declarator.id
                && !matches!(
                    init.get_inner_expression(),
                    Expression::ComputedMemberExpression(_)
                )
            {
                *self.valued.entry(name.name.to_string()).or_default() += 1;
            }
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        self.rename(&assignment.right);
        walk::walk_assignment_expression(self, assignment);
    }
}

/// Whether `token` is written so that [`direct_names`] finds each class it may
/// be: a name, a string, a member, a choice of these, `forwardRef(() => X)` or
/// a `get<Name>Token(..)` call.
fn shows_its_token(token: &Expression<'_>) -> bool {
    match token.get_inner_expression() {
        Expression::Identifier(_)
        | Expression::StringLiteral(_)
        | Expression::StaticMemberExpression(_) => true,
        Expression::ConditionalExpression(choice) => {
            shows_its_token(&choice.consequent) && shows_its_token(&choice.alternate)
        }
        Expression::LogicalExpression(choice) => {
            shows_its_token(&choice.left) && shows_its_token(&choice.right)
        }
        Expression::CallExpression(call) => {
            let Expression::Identifier(callee) = &call.callee else {
                return false;
            };
            if callee.name == "forwardRef" {
                matches!(call.arguments.as_slice(), [Argument::ArrowFunctionExpression(arrow)]
                    if matches!(arrow.get_expression().map(Expression::get_inner_expression),
                        Some(Expression::Identifier(_))))
            } else {
                callee.name.starts_with("get") && callee.name.ends_with("Token")
            }
        }
        _ => false,
    }
}

fn has_spread(object: &oxc_ast::ast::ObjectExpression<'_>) -> bool {
    object
        .properties
        .iter()
        .any(|property| matches!(property, ObjectPropertyKind::SpreadProperty(_)))
}

/// The names `value` hands on as they are, alone, in a list, in a choice or
/// from an arrow function.
fn direct_names(value: &Expression<'_>, names: &mut HashSet<String>) {
    match value.get_inner_expression() {
        Expression::Identifier(name) => {
            names.insert(name.name.to_string());
        }
        Expression::ArrayExpression(list) => {
            for element in &list.elements {
                if let Some(element) = element.as_expression() {
                    direct_names(element, names);
                }
            }
        }
        Expression::ConditionalExpression(choice) => {
            direct_names(&choice.consequent, names);
            direct_names(&choice.alternate, names);
        }
        Expression::LogicalExpression(choice) => {
            direct_names(&choice.left, names);
            direct_names(&choice.right, names);
        }
        // `forwardRef(() => Users)`
        Expression::ArrowFunctionExpression(arrow) => {
            if let Some(value) = arrow.get_expression() {
                direct_names(value, names);
            }
        }
        _ => {}
    }
}

/// Whether a bare name in a provider list is spelled like a class rather than
/// a provider or a list of them.
fn names_a_class(name: &str) -> bool {
    name.starts_with(|first: char| first.is_uppercase())
        && name.contains(|c: char| c.is_lowercase())
        && !["Mock", "Stub", "Fake", "Spy"]
            .iter()
            .any(|word| name.starts_with(word) || name.ends_with(word))
        && ![
            "Mocks",
            "Stubs",
            "Spies",
            "Provider",
            "Providers",
            "Testing",
        ]
        .iter()
        .any(|word| name.ends_with(word))
}

/// The class of `TestBed.createComponent(X)`.
pub(super) fn created_component(expression: &Expression<'_>) -> Option<String> {
    test_bed_argument(expression, &["createComponent"])
}

/// The class `TestBed.inject(X)` (or the older `TestBed.get(X)`) gives.
pub(super) fn injected_class(expression: &Expression<'_>, setups: &ModuleSetups) -> Option<String> {
    test_bed_argument(expression, &["inject", "get"]).filter(|class| setups.injects(class))
}

/// `X` of `TestBed.<method>(X)`, its only argument.
fn test_bed_argument(expression: &Expression<'_>, methods: &[&str]) -> Option<String> {
    let (call, member) = member_call(expression)?;
    if !methods.contains(&member.property.name.as_str())
        || !matches!(&member.object, Expression::Identifier(object) if object.name == "TestBed")
    {
        return None;
    }
    match call.arguments.as_slice() {
        [Argument::Identifier(class)] => Some(class.name.to_string()),
        _ => None,
    }
}
