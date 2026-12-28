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
    ArrayExpressionElement, AssignmentExpression, CallExpression, ObjectProperty, Program,
    VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use std::collections::HashSet;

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
}

impl ModuleSetups {
    pub(super) fn of_program(program: &Program<'_>, imports: &[TypeScriptImport]) -> Self {
        let from = |package: &str| imports.iter().any(|import| import.source == package);
        let (nest, angular) = (from("@nestjs/testing"), from("@angular/core/testing"));
        if !nest && !angular {
            return Self::default();
        }
        let mut reader = Reader {
            imports,
            listed: Vec::new(),
            declared: HashSet::new(),
            setups: Self {
                nest,
                angular,
                ..Self::default()
            },
        };
        reader.visit_program(program);
        reader.setups.hidden |= reader
            .listed
            .iter()
            .any(|name| reader.declared.contains(name) || !names_a_class(name));
        reader.setups
    }

    /// `true` when the file gives `class` no second name that a provider token
    /// could use.
    pub(super) fn known_by_one_name(&self, class: &str) -> bool {
        !self.renamed.contains(class)
    }

    /// `true` when `createComponent(X)` makes an `X`.
    pub(super) fn creates_components(&self) -> bool {
        self.angular && !self.mock_builder
    }

    fn injects(&self, class: &str) -> bool {
        self.creates_components()
            && !self.hidden
            && self.known_by_one_name(class)
            && !self.replaced.contains(class)
            && !self.replaced.contains("TestBed")
    }
}

struct Reader<'i> {
    imports: &'i [TypeScriptImport],
    /// Bare names in provider lists.
    listed: Vec<String>,
    /// Names the file declares with `const`, `let` or `var`.
    declared: HashSet<String>,
    setups: ModuleSetups,
}

impl Reader<'_> {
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
    fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
        match property.key.static_name().as_deref() {
            // A computed key may be `provide`.
            None => direct_names(&property.value, &mut self.setups.replaced),
            Some("provide") => {
                self.setups.hidden |= property.shorthand;
                direct_names(&property.value, &mut self.setups.replaced);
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
            self.setups.mock_builder |= callee == "MockBuilder";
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
        if let BindingPattern::BindingIdentifier(name) = &declarator.id {
            self.declared.insert(name.name.to_string());
        }
        if let Some(init) = &declarator.init {
            self.rename(init);
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        self.rename(&assignment.right);
        walk::walk_assignment_expression(self, assignment);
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
