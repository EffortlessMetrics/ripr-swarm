//! Whether an asserted expression is built only from the owner's return
//! value (#17882).
//!
//! An effect change (`log.push("a")` to `log.push("b")`) is observed by an
//! assertion on the effect's target, not by one on the value the owner
//! returns. `expect(owner(..))` and `const result = owner(..);
//! expect(result)` already read as the return value (#17392). The same value
//! reaches an assertion through many other spellings the test itself writes:
//! a copied local, a declaration followed by an assignment, a type assertion,
//! parentheses, a namespace call, an array or object the test builds around
//! the call, arithmetic on it, a destructured element, an accumulating
//! assignment, an expression-bodied arrow, a conditional.
//!
//! This reader answers one question about the asserted expression: does every
//! value in it come from an owner call, through locals the test body alone
//! writes? It reads the test callback with the parser and refuses anything it
//! does not positively recognise, so a real side channel keeps its reading:
//! an import or outer binding, a member read of a value the owner returned
//! (the returned object may carry the effect), a computed read, a call to
//! anything but the owner, a local a closure writes, and a local the test
//! passes to a call or changes through a member, unless the test wrote every
//! value it puts there ([`rewritten`]).

use super::*;
use oxc_ast::ast::{
    ArrayExpressionElement, AssignmentExpression, AssignmentTarget, CallExpression, CatchParameter,
    ForInStatement, ForOfStatement, FormalParameter, UpdateExpression,
};
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::scope::ScopeFlags;
use std::collections::{HashMap, HashSet};

mod rewritten;

thread_local! {
    /// One verdict per (file, callback text, asserted expression, owner
    /// names): the same assertion is asked about once per changed line.
    static VERDICTS: std::cell::RefCell<HashMap<u64, bool>> =
        std::cell::RefCell::new(HashMap::new());
}

/// `true` when `observed` holds only values derived from a call to one of
/// `owner_names`, through locals the test body binds and nothing else writes.
pub(super) fn observed_reads_only_owner_result(
    observed: &str,
    owner_names: &[&str],
    test: &TypeScriptTest,
) -> bool {
    let body = test.body_text.as_str();
    // Cheap exits: a body that never spells an owner name calls no owner,
    // and an asserted expression with no identifier start reads no local.
    if !owner_names.iter().any(|name| body.contains(name))
        || !observed
            .chars()
            .any(|c| c.is_alphabetic() || c == '_' || c == '$')
    {
        return false;
    }
    let key = {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (&test.file, body, observed, owner_names).hash(&mut hasher);
        hasher.finish()
    };
    if let Some(verdict) = VERDICTS.with(|cache| cache.borrow().get(&key).copied()) {
        return verdict;
    }
    let verdict = read_verdict(observed, owner_names, test);
    VERDICTS.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() >= 512 {
            cache.clear();
        }
        cache.insert(key, verdict);
    });
    verdict
}

fn read_verdict(observed: &str, owner_names: &[&str], test: &TypeScriptTest) -> bool {
    let body = test.body_text.as_str();
    let owners: Vec<String> = owner_names.iter().map(|name| (*name).to_string()).collect();
    let matchers: Vec<String> = test
        .assertions
        .iter()
        .map(|assertion| assertion.matcher.clone())
        .collect();
    let observed = format!("({})", observed.trim());
    // The callback text as written (the registering call or an arrow),
    // parenthesized (`function () {}`), or as a statement list.
    let variants = [
        body.to_string(),
        format!("({body})"),
        format!("function __ripr_test_body() {{\n{body}\n}}"),
    ];
    for source in variants {
        let owners = owners.clone();
        let matchers = matchers.clone();
        let observed = observed.clone();
        let verdict = parse_on_worker(&test.file, &source, move |file, source, allocator| {
            let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
            if parsed.panicked || !parsed.errors.is_empty() {
                return None;
            }
            let asserted = Parser::new(allocator, &observed, source_type_for(file)).parse();
            if asserted.panicked || !asserted.errors.is_empty() {
                return Some(false);
            }
            let [Statement::ExpressionStatement(statement)] = asserted.program.body.as_slice()
            else {
                return Some(false);
            };
            let mut facts = BodyFacts {
                owners: &owners,
                matchers: &matchers,
                ..BodyFacts::default()
            };
            facts.visit_program(&parsed.program);
            let subject = summarize(&statement.expression, &owners);
            let rewritten = matches!(unwrapped(&statement.expression), Expression::Identifier(id)
            if rewritten::holds_a_rewritten_owner_result(
                &parsed.program,
                id.name.as_str(),
                &owners,
            ));
            Some(rewritten || facts.reads_only_owner_result(&subject))
        });
        match verdict {
            Ok(Some(verdict)) => return verdict,
            Ok(None) => continue,
            Err(_) => return false,
        }
    }
    false
}

/// What one expression reads.
#[derive(Default, Clone)]
struct Summary {
    /// Something this reader does not recognise: the value may come from
    /// anywhere.
    opaque: bool,
    /// An owner call is part of the value.
    owner_call: bool,
    /// Locals whose whole value is part of this one.
    names: Vec<String>,
    /// `local.key` reads.
    fields: Vec<(String, String)>,
}

impl Summary {
    fn opaque() -> Self {
        Self {
            opaque: true,
            ..Self::default()
        }
    }

    fn absorb(&mut self, other: Summary) {
        self.opaque |= other.opaque;
        self.owner_call |= other.owner_call;
        self.names.extend(other.names);
        self.fields.extend(other.fields);
    }
}

/// One write of a local: its declaration or an assignment to it.
struct Write {
    value: Summary,
    /// The plain keys of an object literal value, each with its own summary.
    /// `None` when the value is not such a literal.
    keys: Option<HashMap<String, Summary>>,
    declaration: bool,
    function_depth: usize,
}

#[derive(Default)]
struct BodyFacts<'s> {
    owners: &'s [String],
    matchers: &'s [String],
    writes: HashMap<String, Vec<Write>>,
    /// Locals whose value the body can change in a way this reader does not
    /// follow, and names bound by something other than a variable declarator.
    refused: HashSet<String>,
    /// A destructuring assignment: any local may be its target.
    refuse_all: bool,
    function_depth: usize,
}

const GLOBAL_VALUES: [&str; 3] = ["undefined", "NaN", "Infinity"];

fn summarize(expression: &Expression<'_>, owners: &[String]) -> Summary {
    let mut out = Summary::default();
    match expression {
        Expression::NumericLiteral(_)
        | Expression::StringLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_)
        | Expression::BigIntLiteral(_) => {}
        Expression::Identifier(identifier) => {
            let name = identifier.name.as_str();
            if owners.iter().any(|owner| owner == name) {
                // The owner itself as a value, not a call of it.
                return Summary::opaque();
            }
            if !GLOBAL_VALUES.contains(&name) {
                out.names.push(name.to_string());
            }
        }
        Expression::ParenthesizedExpression(inner) => {
            return summarize(&inner.expression, owners);
        }
        Expression::TSAsExpression(inner) => return summarize(&inner.expression, owners),
        Expression::TSSatisfiesExpression(inner) => return summarize(&inner.expression, owners),
        Expression::TSNonNullExpression(inner) => return summarize(&inner.expression, owners),
        Expression::TSTypeAssertion(inner) => return summarize(&inner.expression, owners),
        Expression::AwaitExpression(inner) => return summarize(&inner.argument, owners),
        Expression::CallExpression(call) => {
            if call_is_owner_call(call, owners) {
                // Arguments are not read: `owner(..)` is the owner's return
                // value whatever it is given, as in the #17392 rule.
                out.owner_call = true;
            } else if !call.optional
                && call.arguments.is_empty()
                && let Expression::Identifier(callee) = &call.callee
            {
                // A local arrow the test wrote; its body decides.
                out.names.push(callee.name.to_string());
            } else {
                return Summary::opaque();
            }
        }
        Expression::ArrowFunctionExpression(arrow) => {
            let Some(body) = arrow.get_expression() else {
                return Summary::opaque();
            };
            if !arrow.params.items.is_empty() || arrow.params.rest.is_some() {
                return Summary::opaque();
            }
            return summarize(body, owners);
        }
        Expression::BinaryExpression(binary) => {
            out.absorb(summarize(&binary.left, owners));
            out.absorb(summarize(&binary.right, owners));
        }
        Expression::LogicalExpression(logical) => {
            out.absorb(summarize(&logical.left, owners));
            out.absorb(summarize(&logical.right, owners));
        }
        Expression::UnaryExpression(unary) => {
            if matches!(unary.operator, oxc_syntax::operator::UnaryOperator::Delete) {
                return Summary::opaque();
            }
            return summarize(&unary.argument, owners);
        }
        Expression::ConditionalExpression(conditional) => {
            out.absorb(summarize(&conditional.test, owners));
            out.absorb(summarize(&conditional.consequent, owners));
            out.absorb(summarize(&conditional.alternate, owners));
        }
        Expression::TemplateLiteral(template) => {
            for part in &template.expressions {
                out.absorb(summarize(part, owners));
            }
        }
        Expression::ArrayExpression(array) => {
            for element in &array.elements {
                match element {
                    ArrayExpressionElement::SpreadElement(spread) => {
                        out.absorb(summarize(&spread.argument, owners));
                    }
                    ArrayExpressionElement::Elision(_) => {}
                    other => match other.as_expression() {
                        Some(expression) => out.absorb(summarize(expression, owners)),
                        None => return Summary::opaque(),
                    },
                }
            }
        }
        Expression::ObjectExpression(object) => match object_keys(object, owners) {
            Some(keys) => {
                for (_, value) in keys {
                    out.absorb(value);
                }
            }
            None => return Summary::opaque(),
        },
        Expression::StaticMemberExpression(member) => {
            // Only a key of an object the test itself built resolves; a
            // member of a value the owner returned may carry the effect.
            match &member.object {
                Expression::Identifier(object) if !member.optional => {
                    out.fields
                        .push((object.name.to_string(), member.property.name.to_string()));
                }
                _ => return Summary::opaque(),
            }
        }
        _ => return Summary::opaque(),
    }
    out
}

/// The plain `key: value` and shorthand properties of an object literal.
/// `None` when it has a spread, a computed key, a method or an accessor.
fn object_keys(
    object: &oxc_ast::ast::ObjectExpression<'_>,
    owners: &[String],
) -> Option<Vec<(String, Summary)>> {
    let mut keys = Vec::new();
    for property in &object.properties {
        let ObjectPropertyKind::ObjectProperty(property) = property else {
            return None;
        };
        if property.computed || property.method || property.kind != oxc_ast::ast::PropertyKind::Init
        {
            return None;
        }
        let key = match &property.key {
            PropertyKey::StaticIdentifier(name) => name.name.to_string(),
            PropertyKey::StringLiteral(name) => name.value.to_string(),
            _ => return None,
        };
        keys.push((key, summarize(&property.value, owners)));
    }
    Some(keys)
}

fn call_is_owner_call(call: &CallExpression<'_>, owners: &[String]) -> bool {
    match unwrapped(&call.callee) {
        Expression::Identifier(callee) => owners.iter().any(|owner| owner == callee.name.as_str()),
        // `ns.owner(..)` and a method owner's `receiver.owner(..)`.
        Expression::StaticMemberExpression(member) => owners
            .iter()
            .any(|owner| owner == member.property.name.as_str()),
        _ => false,
    }
}

fn unwrapped<'e, 'a>(mut expression: &'e Expression<'a>) -> &'e Expression<'a> {
    loop {
        expression = match expression {
            Expression::ParenthesizedExpression(inner) => &inner.expression,
            Expression::TSAsExpression(inner) => &inner.expression,
            Expression::TSSatisfiesExpression(inner) => &inner.expression,
            Expression::TSNonNullExpression(inner) => &inner.expression,
            Expression::TSTypeAssertion(inner) => &inner.expression,
            other => return other,
        };
    }
}

/// The root identifier of a member chain (`a` in `a.b[c].d`).
fn member_root<'e>(mut expression: &'e Expression<'_>) -> Option<&'e str> {
    loop {
        expression = match unwrapped(expression) {
            Expression::StaticMemberExpression(member) => &member.object,
            Expression::ComputedMemberExpression(member) => &member.object,
            Expression::PrivateFieldExpression(member) => &member.object,
            Expression::Identifier(identifier) => return Some(identifier.name.as_str()),
            _ => return None,
        };
    }
}

/// Every identifier a call argument hands over directly: itself, spread, or
/// inside an array or object literal.
fn handed_over(expression: &Expression<'_>, out: &mut Vec<String>) {
    match unwrapped(expression) {
        Expression::Identifier(identifier) => out.push(identifier.name.to_string()),
        Expression::ArrayExpression(array) => {
            for element in &array.elements {
                match element {
                    ArrayExpressionElement::SpreadElement(spread) => {
                        handed_over(&spread.argument, out);
                    }
                    ArrayExpressionElement::Elision(_) => {}
                    other => {
                        if let Some(expression) = other.as_expression() {
                            handed_over(expression, out);
                        }
                    }
                }
            }
        }
        Expression::ObjectExpression(object) => {
            for property in &object.properties {
                match property {
                    ObjectPropertyKind::ObjectProperty(property) => {
                        handed_over(&property.value, out);
                    }
                    ObjectPropertyKind::SpreadProperty(spread) => {
                        handed_over(&spread.argument, out);
                    }
                }
            }
        }
        _ => {}
    }
}

/// The names a binding pattern declares. `None` when the pattern holds a
/// default value, whose expression would also feed the binding.
fn pattern_names(pattern: &BindingPattern<'_>, out: &mut Vec<String>) -> Option<()> {
    match pattern {
        BindingPattern::BindingIdentifier(identifier) => out.push(identifier.name.to_string()),
        BindingPattern::ArrayPattern(array) => {
            for element in array.elements.iter().flatten() {
                pattern_names(element, out)?;
            }
            if let Some(rest) = &array.rest {
                pattern_names(&rest.argument, out)?;
            }
        }
        BindingPattern::ObjectPattern(object) => {
            for property in &object.properties {
                if property.computed {
                    return None;
                }
                pattern_names(&property.value, out)?;
            }
            if let Some(rest) = &object.rest {
                pattern_names(&rest.argument, out)?;
            }
        }
        BindingPattern::AssignmentPattern(_) => return None,
    }
    Some(())
}

/// Whether a destructuring declaration only takes whole elements out of an
/// array or object literal the test wrote in place: `const [a] = [owner()]`,
/// `const { a } = { a: owner() }`. A nested pattern, a spread in the literal
/// or any other initializer (`const { log } = owner()`, `const [a] = local`)
/// reads inside a value this reader did not see being built.
fn picks_whole_elements_of_test_literal(
    pattern: &BindingPattern<'_>,
    init: &Expression<'_>,
) -> bool {
    let plain =
        |pattern: &BindingPattern<'_>| matches!(pattern, BindingPattern::BindingIdentifier(_));
    match (pattern, unwrapped(init)) {
        (BindingPattern::ArrayPattern(array), Expression::ArrayExpression(literal)) => {
            array.elements.iter().flatten().all(plain)
                && array.rest.as_ref().is_none_or(|rest| plain(&rest.argument))
                && !literal
                    .elements
                    .iter()
                    .any(|element| matches!(element, ArrayExpressionElement::SpreadElement(_)))
        }
        (BindingPattern::ObjectPattern(object), Expression::ObjectExpression(literal)) => {
            object
                .properties
                .iter()
                .all(|property| !property.computed && plain(&property.value))
                && object
                    .rest
                    .as_ref()
                    .is_none_or(|rest| plain(&rest.argument))
                && literal
                    .properties
                    .iter()
                    .all(|property| matches!(property, ObjectPropertyKind::ObjectProperty(_)))
        }
        _ => false,
    }
}

/// Every name a pattern binds, defaults included: for bindings this reader
/// refuses outright (parameters, loop heads, catch clauses).
fn all_pattern_names(pattern: &BindingPattern<'_>, out: &mut Vec<String>) {
    match pattern {
        BindingPattern::BindingIdentifier(identifier) => out.push(identifier.name.to_string()),
        BindingPattern::ArrayPattern(array) => {
            for element in array.elements.iter().flatten() {
                all_pattern_names(element, out);
            }
            if let Some(rest) = &array.rest {
                all_pattern_names(&rest.argument, out);
            }
        }
        BindingPattern::ObjectPattern(object) => {
            for property in &object.properties {
                all_pattern_names(&property.value, out);
            }
            if let Some(rest) = &object.rest {
                all_pattern_names(&rest.argument, out);
            }
        }
        BindingPattern::AssignmentPattern(assignment) => {
            all_pattern_names(&assignment.left, out);
        }
    }
}

impl BodyFacts<'_> {
    fn refuse(&mut self, names: Vec<String>) {
        self.refused.extend(names);
    }

    fn record(
        &mut self,
        name: String,
        value: Summary,
        keys: Option<HashMap<String, Summary>>,
        declaration: bool,
    ) {
        self.writes.entry(name).or_default().push(Write {
            value,
            keys,
            declaration,
            function_depth: self.function_depth,
        });
    }

    /// An assertion call reads its arguments; it does not keep or change
    /// them. The same exemptions as the #7497 mutation scan: `expect` and
    /// `assert` roots, any `*.expect`, and a call whose final member is a
    /// matcher this test's assertions recorded.
    fn call_is_assertion(&self, call: &CallExpression<'_>) -> bool {
        let callee = unwrapped(&call.callee);
        let root = match callee {
            Expression::Identifier(identifier) => Some(identifier.name.as_str()),
            other => member_root(other),
        };
        if matches!(root, Some("expect" | "assert")) {
            return true;
        }
        let Expression::StaticMemberExpression(member) = callee else {
            return false;
        };
        let last = member.property.name.as_str();
        last == "expect" || self.matchers.iter().any(|matcher| matcher == last)
    }

    fn reads_only_owner_result(&self, subject: &Summary) -> bool {
        if self.refuse_all {
            return false;
        }
        let mut visiting = HashSet::new();
        self.summary_owner_only(subject, &mut visiting) == Some(true)
    }

    /// `Some(reaches an owner call)` when every value in `summary` derives
    /// from owner calls and literals; `None` when anything else feeds it.
    fn summary_owner_only(
        &self,
        summary: &Summary,
        visiting: &mut HashSet<String>,
    ) -> Option<bool> {
        if summary.opaque {
            return None;
        }
        let mut owner = summary.owner_call;
        for name in &summary.names {
            owner |= self.local_owner_only(name, visiting)?;
        }
        for (object, key) in &summary.fields {
            if self.refused.contains(object) {
                return None;
            }
            // The object is one literal the test declared once.
            let [write] = self.writes.get(object)?.as_slice() else {
                return None;
            };
            if !write.declaration {
                return None;
            }
            let value = write.keys.as_ref()?.get(key)?;
            owner |= self.summary_owner_only(value, visiting)?;
        }
        Some(owner)
    }

    fn local_owner_only(&self, name: &str, visiting: &mut HashSet<String>) -> Option<bool> {
        if self.refused.contains(name) {
            return None;
        }
        // An import, a global or an outer binding has no write here.
        let writes = self.writes.get(name)?;
        if writes.iter().filter(|write| write.declaration).count() != 1 {
            return None;
        }
        // A write from another function (a callback the owner or a helper
        // runs) is the classic side channel.
        let depth = writes.first()?.function_depth;
        if writes.iter().any(|write| write.function_depth != depth) {
            return None;
        }
        if !visiting.insert(name.to_string()) {
            // Already being decided further up: it adds nothing new.
            return Some(false);
        }
        let mut owner = false;
        for write in writes {
            owner |= self.summary_owner_only(&write.value, visiting)?;
        }
        visiting.remove(name);
        Some(owner)
    }
}

impl<'a> Visit<'a> for BodyFacts<'_> {
    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        let value = declarator
            .init
            .as_ref()
            .map(|init| summarize(init, self.owners))
            .unwrap_or_default();
        match &declarator.id {
            BindingPattern::BindingIdentifier(identifier) => {
                let keys = match declarator.init.as_ref().map(unwrapped) {
                    Some(Expression::ObjectExpression(object)) => {
                        object_keys(object, self.owners).map(|keys| keys.into_iter().collect())
                    }
                    _ => None,
                };
                self.record(identifier.name.to_string(), value, keys, true);
            }
            pattern => {
                let mut names = Vec::new();
                let whole_elements = declarator
                    .init
                    .as_ref()
                    .is_some_and(|init| picks_whole_elements_of_test_literal(pattern, init));
                if whole_elements && pattern_names(pattern, &mut names).is_some() {
                    // Each name is a whole element of a literal the test
                    // wrote, so it is some part of that initializer.
                    for name in names {
                        self.record(name, value.clone(), None, true);
                    }
                } else {
                    // Any other destructuring is a member read: of the
                    // owner's returned value it may carry the effect target.
                    let mut names = Vec::new();
                    all_pattern_names(pattern, &mut names);
                    self.refuse(names);
                }
            }
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        match &assignment.left {
            AssignmentTarget::AssignmentTargetIdentifier(target) => {
                let value = summarize(&assignment.right, self.owners);
                self.record(target.name.to_string(), value, None, false);
            }
            AssignmentTarget::StaticMemberExpression(member) => {
                self.refuse(
                    member_root(&member.object)
                        .map(str::to_string)
                        .into_iter()
                        .collect(),
                );
            }
            AssignmentTarget::ComputedMemberExpression(member) => {
                self.refuse(
                    member_root(&member.object)
                        .map(str::to_string)
                        .into_iter()
                        .collect(),
                );
            }
            _ => self.refuse_all = true,
        }
        walk::walk_assignment_expression(self, assignment);
    }

    fn visit_update_expression(&mut self, update: &UpdateExpression<'a>) {
        // `count++` on a plain local adds nothing foreign; on anything else
        // the target is unknown.
        if !matches!(
            update.argument,
            oxc_ast::ast::SimpleAssignmentTarget::AssignmentTargetIdentifier(_)
        ) {
            self.refuse_all = true;
        }
        walk::walk_update_expression(self, update);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if !self.call_is_assertion(call) {
            let mut names = Vec::new();
            for argument in &call.arguments {
                match argument {
                    Argument::SpreadElement(spread) => handed_over(&spread.argument, &mut names),
                    other => {
                        if let Some(expression) = other.as_expression() {
                            handed_over(expression, &mut names);
                        }
                    }
                }
            }
            // `local.method(args)` can write the arguments into the local.
            if !call.arguments.is_empty()
                && let Expression::StaticMemberExpression(member) = unwrapped(&call.callee)
                && !call_is_owner_call(call, self.owners)
                && let Some(root) = member_root(&member.object)
            {
                names.push(root.to_string());
            }
            self.refuse(names);
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        if let Some(id) = &function.id {
            self.refused.insert(id.name.to_string());
        }
        self.function_depth += 1;
        walk::walk_function(self, function, flags);
        self.function_depth -= 1;
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.function_depth += 1;
        walk::walk_arrow_function_expression(self, arrow);
        self.function_depth -= 1;
    }

    fn visit_formal_parameter(&mut self, parameter: &FormalParameter<'a>) {
        let mut names = Vec::new();
        all_pattern_names(&parameter.pattern, &mut names);
        self.refuse(names);
        walk::walk_formal_parameter(self, parameter);
    }

    fn visit_catch_parameter(&mut self, parameter: &CatchParameter<'a>) {
        let mut names = Vec::new();
        all_pattern_names(&parameter.pattern, &mut names);
        self.refuse(names);
        walk::walk_catch_parameter(self, parameter);
    }

    fn visit_for_in_statement(&mut self, statement: &ForInStatement<'a>) {
        self.refuse_loop_head(&statement.left);
        walk::walk_for_in_statement(self, statement);
    }

    fn visit_for_of_statement(&mut self, statement: &ForOfStatement<'a>) {
        self.refuse_loop_head(&statement.left);
        walk::walk_for_of_statement(self, statement);
    }

    fn visit_class(&mut self, class: &Class<'a>) {
        if let Some(id) = &class.id {
            self.refused.insert(id.name.to_string());
        }
        walk::walk_class(self, class);
    }
}

impl BodyFacts<'_> {
    /// A loop head binds its name from the iterated value on every turn.
    fn refuse_loop_head(&mut self, left: &oxc_ast::ast::ForStatementLeft<'_>) {
        match left {
            oxc_ast::ast::ForStatementLeft::VariableDeclaration(declaration) => {
                let mut names = Vec::new();
                for declarator in &declaration.declarations {
                    all_pattern_names(&declarator.id, &mut names);
                }
                self.refuse(names);
            }
            _ => self.refuse_all = true,
        }
    }
}
