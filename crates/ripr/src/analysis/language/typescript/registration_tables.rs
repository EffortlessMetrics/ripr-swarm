//! RIPR-SPEC-0243 rule 21b: what a registration loop's bindings hold when the
//! table it iterates is a literal written in the test file (#18939).
//!
//! `for (const [platform, cases] of Object.entries(globs))` over a literal
//! `globs` binds `cases` to one of the literal's own arrays each iteration,
//! so an inner `for (const [path, glob, expected, todo] of cases)` runs when
//! one of those arrays has a row, and an `if (todo) ... else ...` around a
//! registration takes its `else` arm when some row leaves `todo` unset. Both
//! facts are read from the literal; neither is guessed.
//!
//! Three parts, each fail-closed:
//!
//! - [`TableValue`]: the literal's shape, with every value that is not an
//!   array, an object or a constant recorded as unknown;
//! - [`TableUses`]: one pass over the file that refuses a name the file
//!   writes, mutates, aliases or hands to other code. Every use is unsafe
//!   unless it is one of the listed read-only forms (an allowlist);
//! - [`may_exit_early`]: a `return`, `continue` or `break` that can leave a
//!   statement list before a later registration runs.

use super::oracle::constant_condition_value;
use super::tests_extract::runtime_expression;
use oxc_ast::ast::{
    BindingIdentifier, BindingPattern, CallExpression, Expression, ForInStatement, ForOfStatement,
    ForStatementLeft, IdentifierReference, IfStatement, MemberExpression, ObjectPropertyKind,
    Program, PropertyKey, PropertyKind, Statement, TSTypeQuery, UnaryExpression, UpdateExpression,
    WithStatement,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;
use oxc_syntax::operator::{BinaryOperator, UnaryOperator};
use std::collections::{HashMap, HashSet};

/// Literal nodes read per table. A larger table reads as unknown from the
/// container that runs out.
const MAX_TABLE_NODES: usize = 4096;

/// The part of a literal the registration walk reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TableValue {
    /// An array literal with no spread or hole, element by element.
    Array(Vec<TableValue>),
    /// An object literal of plain, distinct, non-computed properties.
    Object(Vec<(String, TableValue)>),
    /// A constant that is truthy (`true`, `1`, `"a"`).
    Truthy,
    /// A constant that is falsy (`false`, `0`, `""`, `null`), or an array
    /// position past the end of its row.
    Falsy,
    Unknown,
}

/// Own keys of an object literal that the reads [`TableUses`] treats as
/// harmless would reach: `.length`, and the conversions `join` and
/// `toString` call on each element.
const OWN_KEYS_READS_REACH: [&str; 4] = ["length", "toString", "toLocaleString", "valueOf"];

/// The shape of `expression` when it is a literal.
pub(crate) fn table_value(expression: &Expression<'_>) -> TableValue {
    let mut budget = MAX_TABLE_NODES;
    value_of(expression, &mut budget)
}

fn value_of(expression: &Expression<'_>, budget: &mut usize) -> TableValue {
    if *budget == 0 {
        return TableValue::Unknown;
    }
    *budget -= 1;
    match runtime_expression(expression) {
        Expression::ArrayExpression(array) => {
            let mut elements = Vec::with_capacity(array.elements.len());
            for element in &array.elements {
                // A spread or a hole makes the length or a position unknown.
                let Some(element) = element.as_expression() else {
                    return TableValue::Unknown;
                };
                if *budget == 0 {
                    return TableValue::Unknown;
                }
                elements.push(value_of(element, budget));
            }
            TableValue::Array(elements)
        }
        Expression::ObjectExpression(object) => {
            let mut entries: Vec<(String, TableValue)> =
                Vec::with_capacity(object.properties.len());
            for property in &object.properties {
                let ObjectPropertyKind::ObjectProperty(property) = property else {
                    return TableValue::Unknown;
                };
                // Bounds the repeated-key scan below as well.
                if *budget == 0 {
                    return TableValue::Unknown;
                }
                if property.computed || property.kind != PropertyKind::Init {
                    return TableValue::Unknown;
                }
                let key = match &property.key {
                    PropertyKey::StaticIdentifier(identifier) => identifier.name.to_string(),
                    PropertyKey::StringLiteral(literal) => literal.value.to_string(),
                    _ => return TableValue::Unknown,
                };
                // A repeated key is one entry at runtime, and `__proto__`
                // sets the prototype instead of adding one. An own `length`
                // makes `x.length` hand out a value instead of a count, and
                // an own conversion method runs when an enclosing array is
                // joined, with the entry as `this` (review of #19085).
                if key == "__proto__"
                    || OWN_KEYS_READS_REACH.contains(&key.as_str())
                    || entries.iter().any(|(seen, _)| *seen == key)
                {
                    return TableValue::Unknown;
                }
                entries.push((key, value_of(&property.value, budget)));
            }
            TableValue::Object(entries)
        }
        other => match constant_condition_value(other) {
            Some(true) => TableValue::Truthy,
            Some(false) => TableValue::Falsy,
            None => TableValue::Unknown,
        },
    }
}

/// `Object.entries`, `Object.keys` or `Object.values`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Enumeration {
    Entries,
    Keys,
    Values,
}

/// `Object.entries(x)` / `Object.keys(x)` / `Object.values(x)`: which one,
/// and `x`.
pub(crate) fn object_enumeration<'b, 'a>(
    call: &'b CallExpression<'a>,
) -> Option<(Enumeration, &'b Expression<'a>)> {
    let Expression::StaticMemberExpression(member) = &call.callee else {
        return None;
    };
    if !matches!(&member.object, Expression::Identifier(object) if object.name == "Object") {
        return None;
    }
    let enumeration = match member.property.name.as_str() {
        "entries" => Enumeration::Entries,
        "keys" => Enumeration::Keys,
        "values" => Enumeration::Values,
        _ => return None,
    };
    let [argument] = call.arguments.as_slice() else {
        return None;
    };
    Some((enumeration, argument.as_expression()?))
}

/// What each iteration of a `for...of` over `value` (or over an
/// `Object.*` enumeration of it) binds. `None` when `value` is not a known
/// array or object.
pub(crate) fn iterated(
    value: &TableValue,
    enumeration: Option<Enumeration>,
) -> Option<Vec<TableValue>> {
    let entry = |value: &TableValue| TableValue::Array(vec![TableValue::Unknown, value.clone()]);
    Some(match (value, enumeration) {
        (TableValue::Array(elements), None | Some(Enumeration::Values)) => elements.clone(),
        (TableValue::Array(elements), Some(Enumeration::Entries)) => {
            elements.iter().map(entry).collect()
        }
        (TableValue::Array(elements), Some(Enumeration::Keys)) => {
            vec![TableValue::Unknown; elements.len()]
        }
        (TableValue::Object(entries), Some(Enumeration::Values)) => {
            entries.iter().map(|(_, value)| value.clone()).collect()
        }
        (TableValue::Object(entries), Some(Enumeration::Entries)) => {
            entries.iter().map(|(_, value)| entry(value)).collect()
        }
        (TableValue::Object(entries), Some(Enumeration::Keys)) => {
            vec![TableValue::Unknown; entries.len()]
        }
        _ => return None,
    })
}

/// Names `Object.prototype` answers for an object that lacks the key, so a
/// missing key is not known to read `undefined`.
const PROTOTYPE_NAMES: [&str; 8] = [
    "constructor",
    "hasOwnProperty",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toLocaleString",
    "toString",
    "valueOf",
    "__proto__",
];

/// Bind each name of a loop-header `pattern` to the values it takes over the
/// iterations in `values`. A name with a default, a rest element or a key
/// the pattern reads twice, and every name of an object pattern that holds
/// a computed or numeric key, is left unbound, which reads as unknown.
pub(crate) fn bind_pattern(
    pattern: &BindingPattern<'_>,
    values: &[TableValue],
    out: &mut Vec<(String, Vec<TableValue>)>,
) {
    match pattern {
        BindingPattern::BindingIdentifier(identifier) => {
            out.push((identifier.name.to_string(), values.to_vec()));
        }
        BindingPattern::ArrayPattern(array) => {
            for (index, element) in array.elements.iter().enumerate() {
                let Some(element) = element else {
                    continue;
                };
                let at: Vec<TableValue> = values
                    .iter()
                    .map(|value| match value {
                        // Past the end of a spread-free literal row the
                        // position reads `undefined`.
                        TableValue::Array(elements) => {
                            elements.get(index).cloned().unwrap_or(TableValue::Falsy)
                        }
                        _ => TableValue::Unknown,
                    })
                    .collect();
                bind_pattern(element, &at, out);
            }
        }
        BindingPattern::ObjectPattern(object) => {
            let key_of = |property: &oxc_ast::ast::BindingProperty<'_>| match &property.key {
                _ if property.computed => None,
                PropertyKey::StaticIdentifier(identifier) => Some(identifier.name.to_string()),
                PropertyKey::StringLiteral(literal) => Some(literal.value.to_string()),
                _ => None,
            };
            // A computed key can spell any of the pattern's other keys
            // (`{ cases, [k]: other }`), so beside one no name is read.
            let keys: Vec<Option<String>> = object.properties.iter().map(key_of).collect();
            // The same holds for a numeric key (`{ '1': cases, 1: alias }`).
            if keys.iter().any(Option::is_none) {
                return;
            }
            for (property, key) in object.properties.iter().zip(&keys) {
                let Some(key) = key.as_deref() else {
                    continue;
                };
                // `{ cases, cases: alias }` binds one value under two names,
                // and the use scan follows names: a change through one
                // would leave the other read as written (review of #19085).
                if keys
                    .iter()
                    .filter(|other| other.as_deref() == Some(key))
                    .count()
                    > 1
                {
                    continue;
                }
                let at: Vec<TableValue> = values
                    .iter()
                    .map(|value| match value {
                        TableValue::Object(entries) => entries
                            .iter()
                            .find(|(name, _)| name == key)
                            .map(|(_, value)| value.clone())
                            .unwrap_or(
                                if PROTOTYPE_NAMES.contains(&key) || key.starts_with("__") {
                                    TableValue::Unknown
                                } else {
                                    TableValue::Falsy
                                },
                            ),
                        _ => TableValue::Unknown,
                    })
                    .collect();
                bind_pattern(&property.value, &at, out);
            }
        }
        BindingPattern::AssignmentPattern(_) => {}
    }
}

/// Whether destructuring each of `values` with `pattern` is known not to
/// throw: an array pattern needs an array, an object pattern anything but
/// `null`/`undefined`. A row the pattern cannot take apart throws while the
/// file is collected, and nothing it registers runs (review of #19085).
pub(crate) fn pattern_fits(pattern: &BindingPattern<'_>, values: &[TableValue]) -> bool {
    fits(pattern, values, false)
}

/// The reverse reading for a loop another rule already walks: some row is
/// known not to fit. An unknown row (a call, a spread) is given the benefit
/// of the doubt here, as that rule gives it.
pub(crate) fn pattern_throws(pattern: &BindingPattern<'_>, values: &[TableValue]) -> bool {
    !fits(pattern, values, true)
}

fn fits(pattern: &BindingPattern<'_>, values: &[TableValue], unknown_fits: bool) -> bool {
    let unknown = |value: &TableValue| unknown_fits && *value == TableValue::Unknown;
    match pattern {
        BindingPattern::BindingIdentifier(_) => true,
        BindingPattern::ArrayPattern(array) => {
            values
                .iter()
                .all(|value| matches!(value, TableValue::Array(_)) || unknown(value))
                && array.elements.iter().enumerate().all(|(index, element)| {
                    let Some(element) = element else {
                        return true;
                    };
                    let at: Vec<TableValue> = values
                        .iter()
                        .map(|value| match value {
                            TableValue::Array(elements) => {
                                elements.get(index).cloned().unwrap_or(TableValue::Falsy)
                            }
                            _ => TableValue::Unknown,
                        })
                        .collect();
                    fits(element, &at, unknown_fits)
                })
        }
        BindingPattern::ObjectPattern(object) => {
            values.iter().all(|value| {
                !matches!(value, TableValue::Falsy | TableValue::Unknown) || unknown(value)
            }) && object.properties.iter().all(|property| {
                if matches!(property.value, BindingPattern::BindingIdentifier(_)) {
                    return true;
                }
                let key = match &property.key {
                    _ if property.computed => return unknown_fits,
                    PropertyKey::StaticIdentifier(identifier) => identifier.name.as_str(),
                    PropertyKey::StringLiteral(literal) => literal.value.as_str(),
                    _ => return unknown_fits,
                };
                let at: Vec<TableValue> = values
                    .iter()
                    .map(|value| match value {
                        TableValue::Object(entries) => entries
                            .iter()
                            .find(|(name, _)| name == key)
                            .map(|(_, value)| value.clone())
                            .unwrap_or(
                                if PROTOTYPE_NAMES.contains(&key) || key.starts_with("__") {
                                    TableValue::Unknown
                                } else {
                                    TableValue::Falsy
                                },
                            ),
                        _ => TableValue::Unknown,
                    })
                    .collect();
                fits(&property.value, &at, unknown_fits)
            })
        }
        // A default applies only to `undefined`; what it destructures
        // otherwise is the value, which only a plain name always takes.
        BindingPattern::AssignmentPattern(assignment) => {
            unknown_fits || matches!(assignment.left, BindingPattern::BindingIdentifier(_))
        }
    }
}

/// Whether some value in a set is truthy, and whether some is falsy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Truthiness {
    pub(crate) some_truthy: bool,
    pub(crate) some_falsy: bool,
}

impl Truthiness {
    pub(crate) fn negated(self) -> Self {
        Self {
            some_truthy: self.some_falsy,
            some_falsy: self.some_truthy,
        }
    }
}

/// The truthiness of every value in `values`; `None` when any is unknown.
pub(crate) fn truthiness(values: &[TableValue]) -> Option<Truthiness> {
    let mut result = Truthiness {
        some_truthy: false,
        some_falsy: false,
    };
    for value in values {
        match value {
            TableValue::Array(_) | TableValue::Object(_) | TableValue::Truthy => {
                result.some_truthy = true;
            }
            TableValue::Falsy => result.some_falsy = true,
            TableValue::Unknown => return None,
        }
    }
    (result.some_truthy || result.some_falsy).then_some(result)
}

/// How the file uses one name, whatever scope each use is in. Scope-blind on
/// purpose: a use of a same-named local counts against the table.
#[derive(Clone, Debug, Default)]
struct NameUse {
    declarations: usize,
    /// Times the name is the iterable of a `for...of`/`for...in`, directly
    /// or under `Object.entries`/`keys`/`values`, or the receiver of
    /// `.forEach`.
    iterations: usize,
    /// The file may add or remove the container's own entries, rebind the
    /// name, or pass the container to code this pass does not read.
    container_touched: bool,
    /// The file may reach the container's elements some other way than by
    /// iterating it: a member read, a copying method, an alias.
    contents_reached: bool,
    /// The file calls a method by name on it (`x.includes(...)`). The
    /// method lists below describe the built-in array methods, so they say
    /// nothing about an object literal, whose own `includes` can be any
    /// function (review of #19085).
    methods_called: bool,
}

/// Array methods that neither change the receiver nor hand out its elements.
const READ_ONLY_METHODS: [&str; 6] = [
    "includes",
    "indexOf",
    "lastIndexOf",
    "join",
    "toString",
    "hasOwnProperty",
];

/// Array methods that leave the receiver's own entries alone and return its
/// elements.
const ELEMENT_METHODS: [&str; 7] = ["slice", "concat", "flat", "entries", "values", "keys", "at"];

/// Array methods that pass each element to a callback. The runtime also
/// passes the array itself as the callback's last argument, so the receiver
/// stays as written only when the callback cannot name that argument
/// ([`callback_cannot_reach_the_array`]).
const CALLBACK_METHODS: [&str; 10] = [
    "map",
    "filter",
    "find",
    "findIndex",
    "findLast",
    "some",
    "every",
    "flatMap",
    "reduce",
    "reduceRight",
];

/// Array methods that only add entries: the rows change, but a non-empty
/// table stays non-empty.
const GROWING_METHODS: [&str; 2] = ["push", "unshift"];

/// Per name, whether the file leaves a literal bound to it as written.
#[derive(Debug, Default)]
pub(crate) struct TableUses {
    names: HashMap<String, NameUse>,
    /// `eval`, `Function` or `with`: code this pass cannot read. Also set
    /// when the file declares or imports a name the rules below trust as a
    /// built-in (`Object`, `JSON`, `Array`, `console`), uses one as a value
    /// (assigns, aliases or passes it, other than to name the constructor),
    /// writes a member of one, reads its `prototype`, names the global
    /// object, calls `stubGlobal`, or reads `arguments`, through which a
    /// callback reaches the array it iterates.
    dynamic_code: bool,
    /// Span starts of references that only name a constructor
    /// (`expect.any(Object)`, `new Array(2)`, `x instanceof Array`).
    named_only: HashSet<u32>,
    /// Span starts of what is handed straight to `expect(...)` and only
    /// compared: a member chain down to a name (`expect(x.constructor)`) or
    /// the callee of `expect(Object.getPrototypeOf(x))`.
    compared_only: HashSet<u32>,
    /// The file declares, spies on, aliases or writes `console`
    /// (`vi.spyOn(console, "warn")` is ordinary test code), so a table
    /// handed to a `console.*` call is no longer known to be only read.
    console_replaced: bool,
    /// Names handed to a `console.*` call as its one argument.
    console_arguments: Vec<String>,
    /// Names one function (or the file itself) declares more than once with
    /// `var` or `function`, in whatever block. Those declarations share one
    /// variable, so a later one can replace the literal an earlier one bound,
    /// and a deferred callback reads the last. `const` and `let` cannot
    /// repeat a name.
    redeclared: HashSet<String>,
}

/// Globals the rules trust by spelling.
const TRUSTED_GLOBALS: [&str; 4] = ["Object", "JSON", "Array", "console"];

impl TableUses {
    pub(crate) fn of_program(program: &Program<'_>) -> Self {
        let mut visitor = UseVisitor {
            uses: Self::default(),
            writing: 0,
            hoisted: vec![HashSet::new()],
        };
        visitor.visit_program(program);
        let mut uses = visitor.uses;
        for global in TRUSTED_GLOBALS {
            if uses
                .names
                .get(global)
                .is_some_and(|uses| uses.declarations > 0)
            {
                uses.distrust(global);
            }
        }
        if uses.console_replaced {
            for name in std::mem::take(&mut uses.console_arguments) {
                let passed = uses.names.entry(name).or_default();
                passed.container_touched = true;
                passed.contents_reached = true;
            }
        }
        uses
    }

    /// The built-in `global` may be replaced in this file. A replaced
    /// `console` only matters to the tables handed to it; any other one
    /// withholds every table.
    fn distrust(&mut self, global: &str) {
        if global == "console" {
            self.console_replaced = true;
        } else {
            self.dynamic_code = true;
        }
    }

    /// `Object` is the global: the file declares or imports nothing by that
    /// name, so `Object.entries` is the built-in.
    pub(crate) fn object_is_global(&self) -> bool {
        !self.dynamic_code
    }

    /// The container bound to `name` keeps the entries its literal has: the
    /// file never writes a member of it, calls a mutating method on it,
    /// rebinds it or passes it on.
    pub(crate) fn container_is_stable(&self, name: &str) -> bool {
        !self.dynamic_code
            && !self.redeclared.contains(name)
            && self
                .names
                .get(name)
                .is_none_or(|uses| !uses.container_touched)
    }

    /// The file calls a method by name on `name`. A table bound to an object
    /// is then not known to stay as written: the listed methods are the
    /// array built-ins, and an object can define its own under those names.
    pub(crate) fn methods_called(&self, name: &str) -> bool {
        self.names.get(name).is_some_and(|uses| uses.methods_called)
    }

    /// Stronger: the elements also stay as written. The name is declared
    /// once in the file, iterated at most once, and reached no other way.
    pub(crate) fn contents_are_stable(&self, name: &str) -> bool {
        !self.dynamic_code
            && self.names.get(name).is_some_and(|uses| {
                uses.declarations == 1
                    && uses.iterations <= 1
                    && !uses.container_touched
                    && !uses.contents_reached
            })
    }
}

/// Names of the global object, through which any built-in can be replaced.
const GLOBAL_OBJECTS: [&str; 4] = ["globalThis", "global", "window", "self"];

/// The static property names of a member chain, innermost first; `None`
/// when a link is computed with anything but a string literal.
fn chain_links<'b>(member: &'b MemberExpression<'_>) -> Option<Vec<&'b str>> {
    let mut links = Vec::new();
    let mut link = Some(member);
    while let Some(member) = link {
        links.push(member.static_property_name()?);
        link = runtime_expression(member.object()).as_member_expression();
    }
    links.reverse();
    Some(links)
}

/// A chain rooted at a trusted global can hand out or change the object its
/// instances inherit from: it names `prototype` other than as
/// `X.prototype.method.call` / `.apply`, or has a computed link.
fn reaches_prototype(member: &MemberExpression<'_>, writing: bool) -> bool {
    match chain_links(member) {
        None => true,
        Some(links) => {
            links.contains(&"prototype")
                && (writing || !matches!(links.as_slice(), ["prototype", _, "call" | "apply"]))
        }
    }
}

/// A chain rooted at the global object stays clear of the built-ins: no
/// link names one, and its first link is not the global object under
/// another name (`window.frames`, `window.top`, `document.defaultView`).
/// `globalThis.fetch` and `window.location.href` are ordinary.
fn global_member_is_ordinary(member: &MemberExpression<'_>) -> bool {
    chain_links(member).is_some_and(|links| {
        links.first().is_some_and(|first| {
            !GLOBAL_OBJECTS.contains(first)
                && !matches!(*first, "frames" | "top" | "parent" | "opener" | "document")
        }) && links.iter().all(|link| {
            !TRUSTED_GLOBALS.contains(link) && !matches!(*link, "eval" | "Function" | "Reflect")
        })
    })
}

/// Member names that reach a built-in without naming it, or replace a
/// global out of sight.
fn reaches_a_builtin_unnamed(property: &str) -> bool {
    matches!(
        property,
        "constructor" | "__proto__" | "getPrototypeOf" | "setPrototypeOf" | "stubGlobal"
    )
}

/// `expect(x).toBeInstanceOf`, `expect(x).not.toBeInstanceOf`: the matcher
/// hangs off a call of `expect`.
fn hangs_off_expect(object: &Expression<'_>) -> bool {
    match runtime_expression(object) {
        Expression::StaticMemberExpression(member) => hangs_off_expect(&member.object),
        Expression::CallExpression(call) => {
            matches!(runtime_expression(&call.callee), Expression::Identifier(callee) if callee.name == "expect")
        }
        _ => false,
    }
}

struct UseVisitor {
    uses: TableUses,
    /// Depth of assignment, update and `delete` targets being visited.
    writing: usize,
    /// Per function being visited, the names it has declared with `var` or
    /// `function` so far. The first set is the file's own.
    hoisted: Vec<HashSet<String>>,
}

impl UseVisitor {
    /// A `var` or `function` declaration of `name` in the innermost function.
    fn hoists(&mut self, name: &str) {
        if let Some(declared) = self.hoisted.last_mut()
            && !declared.insert(name.to_string())
        {
            self.uses.redeclared.insert(name.to_string());
        }
    }

    /// A member chain used as a callee or a template tag where no rule names
    /// the method (`rows["pop"]()`, `rows[0].sort()`, ``rows.pop`x` ``): it
    /// may change what it is called on.
    fn calls_member(&mut self, member: &MemberExpression<'_>) -> bool {
        let Some((root, depth)) = member_root(member) else {
            return false;
        };
        let uses = self.entry(root);
        if depth == 1 {
            uses.container_touched = true;
        }
        uses.contents_reached = true;
        true
    }

    /// Record a bare trusted global in `expression` as only naming its
    /// constructor.
    fn names_constructor(&mut self, expression: &Expression<'_>) {
        if let Expression::Identifier(identifier) = runtime_expression(expression)
            && TRUSTED_GLOBALS.contains(&identifier.name.as_str())
        {
            self.uses.named_only.insert(identifier.span.start);
        }
    }

    fn entry(&mut self, name: &str) -> &mut NameUse {
        // Reached for every use of a name, a member chain's root included
        // (`arguments[2]`, `Function.prototype`).
        if matches!(name, "eval" | "Function" | "arguments" | "stubGlobal") {
            self.uses.dynamic_code = true;
        }
        self.uses.names.entry(name.to_string()).or_default()
    }

    /// Count `right` as an iteration when it is a bare name or an `Object.*`
    /// enumeration of one.
    fn iterates(&mut self, right: &Expression<'_>) -> bool {
        let source = match runtime_expression(right) {
            Expression::CallExpression(call) => match object_enumeration(call) {
                Some((_, argument)) => runtime_expression(argument),
                None => return false,
            },
            other => other,
        };
        let Expression::Identifier(identifier) = source else {
            return false;
        };
        self.entry(identifier.name.as_str()).iterations += 1;
        true
    }

    fn visit_loop_left<'a>(&mut self, left: &ForStatementLeft<'a>) {
        let declares = matches!(left, ForStatementLeft::VariableDeclaration(_));
        if !declares {
            self.writing += 1;
        }
        self.visit_for_statement_left(left);
        if !declares {
            self.writing -= 1;
        }
    }
}

/// The root name of a member chain (`rows[0].out` -> `rows`) and the number
/// of member steps from it.
fn member_root<'b, 'a>(member: &'b MemberExpression<'a>) -> Option<(&'b str, usize)> {
    let mut depth = 1;
    let mut object = runtime_expression(member.object());
    loop {
        match object {
            Expression::Identifier(identifier) => return Some((identifier.name.as_str(), depth)),
            Expression::StaticMemberExpression(inner) => object = runtime_expression(&inner.object),
            Expression::ComputedMemberExpression(inner) => {
                object = runtime_expression(&inner.object);
            }
            _ => return None,
        }
        depth += 1;
    }
}

/// The callback of an array method is written in place and declares at
/// most `own` parameters, none a rest: the array, passed after them, has no
/// name inside it. (`arguments` anywhere in the file withholds every table.)
fn callback_cannot_reach_the_array(call: &CallExpression<'_>, own: usize) -> bool {
    let Some(callback) = call.arguments.first() else {
        return false;
    };
    let params = match callback {
        oxc_ast::ast::Argument::ArrowFunctionExpression(function) => &function.params,
        oxc_ast::ast::Argument::FunctionExpression(function) => &function.params,
        _ => return false,
    };
    params.items.len() <= own && params.rest.is_none()
}

/// `JSON.stringify(rows)`, `Array.from(rows)`, `Object.freeze(rows)` and
/// `console.log(rows)`: calls that read their argument without adding or
/// removing its entries. The receivers are the built-ins only while the file
/// declares none of those names ([`TRUSTED_GLOBALS`]).
fn callee_only_reads_arguments(callee: &Expression<'_>) -> bool {
    match callee {
        Expression::StaticMemberExpression(member) => {
            let method = member.property.name.as_str();
            matches!(&member.object, Expression::Identifier(object) if object.name == "console")
                || matches!(
                    (&member.object, method),
                    (Expression::Identifier(object), "stringify") if object.name == "JSON"
                )
                || matches!(
                    (&member.object, method),
                    (Expression::Identifier(object), "from") if object.name == "Array"
                )
                || matches!(
                    (&member.object, method),
                    (Expression::Identifier(object), "freeze") if object.name == "Object"
                )
        }
        _ => false,
    }
}

/// `rows.forEach((row) => ...)`: the sole argument is a function written in
/// place that takes at most the row.
fn inline_callback_takes_one_parameter(call: &CallExpression<'_>) -> bool {
    let [callback] = call.arguments.as_slice() else {
        return false;
    };
    let params = match callback {
        oxc_ast::ast::Argument::ArrowFunctionExpression(function) => &function.params,
        oxc_ast::ast::Argument::FunctionExpression(function) => &function.params,
        _ => return false,
    };
    params.items.len() <= 1 && params.rest.is_none()
}

/// `x`, `!x`, `!!x` with parentheses or TypeScript wrappers: a condition
/// that only reads `x`.
fn bare_condition<'b, 'a>(test: &'b Expression<'a>) -> Option<(&'b str, bool)> {
    let mut negated = false;
    let mut expression = runtime_expression(test);
    loop {
        match expression {
            Expression::UnaryExpression(unary) if unary.operator == UnaryOperator::LogicalNot => {
                negated = !negated;
                expression = runtime_expression(&unary.argument);
            }
            Expression::Identifier(identifier) => {
                return Some((identifier.name.as_str(), negated));
            }
            _ => return None,
        }
    }
}

/// The name a condition tests and whether the test is negated, when the
/// condition is a bare `name` or `!name`.
pub(crate) fn condition_name<'b, 'a>(test: &'b Expression<'a>) -> Option<(&'b str, bool)> {
    bare_condition(test)
}

impl<'a> Visit<'a> for UseVisitor {
    /// `const { __proto__: P } = []`, `const { stubGlobal: sg } = vi`: a
    /// pattern key reads the same member a member expression would, and a
    /// computed key can spell any of them.
    fn visit_binding_property(&mut self, it: &oxc_ast::ast::BindingProperty<'a>) {
        let reaches = match &it.key {
            _ if it.computed => true,
            PropertyKey::StaticIdentifier(key) => {
                key.name == "prototype" || reaches_a_builtin_unnamed(key.name.as_str())
            }
            PropertyKey::StringLiteral(key) => {
                key.value == "prototype" || reaches_a_builtin_unnamed(key.value.as_str())
            }
            _ => false,
        };
        if reaches {
            self.uses.dynamic_code = true;
        }
        walk::walk_binding_property(self, it);
    }

    fn visit_variable_declaration(&mut self, it: &oxc_ast::ast::VariableDeclaration<'a>) {
        if it.kind.is_var() {
            for declarator in &it.declarations {
                for name in declarator.id.get_binding_identifiers() {
                    self.hoists(name.name.as_str());
                }
            }
        }
        walk::walk_variable_declaration(self, it);
    }

    fn visit_function(
        &mut self,
        it: &oxc_ast::ast::Function<'a>,
        flags: oxc_syntax::scope::ScopeFlags,
    ) {
        if it.is_function_declaration()
            && let Some(name) = &it.id
        {
            self.hoists(name.name.as_str());
        }
        self.hoisted.push(HashSet::new());
        walk::walk_function(self, it, flags);
        self.hoisted.pop();
    }

    fn visit_arrow_function_expression(&mut self, it: &oxc_ast::ast::ArrowFunctionExpression<'a>) {
        self.hoisted.push(HashSet::new());
        walk::walk_arrow_function_expression(self, it);
        self.hoisted.pop();
    }

    fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
        self.entry(it.name.as_str()).declarations += 1;
    }

    /// Any reference no rule below accounts for: the value may be aliased,
    /// passed on or rebound, so nothing is known about it afterwards.
    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        if TRUSTED_GLOBALS.contains(&it.name.as_str()) {
            if self.uses.named_only.contains(&it.span.start) {
                return;
            }
            // `Object = ...`, `const O = Object`, `vi.spyOn(Object, ...)`:
            // the built-in may be replaced where this pass cannot follow.
            self.uses.distrust(it.name.as_str());
        }
        // The global object as a value: `vi.spyOn(globalThis, "Object")`.
        if GLOBAL_OBJECTS.contains(&it.name.as_str())
            && self
                .uses
                .names
                .get(it.name.as_str())
                .is_none_or(|uses| uses.declarations == 0)
        {
            self.uses.dynamic_code = true;
        }
        let uses = self.entry(it.name.as_str());
        uses.container_touched = true;
        uses.contents_reached = true;
    }

    fn visit_new_expression(&mut self, it: &oxc_ast::ast::NewExpression<'a>) {
        self.names_constructor(&it.callee);
        walk::walk_new_expression(self, it);
    }

    fn visit_binary_expression(&mut self, it: &oxc_ast::ast::BinaryExpression<'a>) {
        if it.operator == BinaryOperator::Instanceof {
            self.names_constructor(&it.right);
        }
        walk::walk_binary_expression(self, it);
    }

    fn visit_with_statement(&mut self, it: &WithStatement<'a>) {
        self.uses.dynamic_code = true;
        walk::walk_with_statement(self, it);
    }

    /// `import r = t.x` binds `r` to the value at that path, and the type
    /// name visit below skips the path, so `r.pop()` would go unseen.
    fn visit_ts_import_equals_declaration(
        &mut self,
        it: &oxc_ast::ast::TSImportEqualsDeclaration<'a>,
    ) {
        if !matches!(
            it.module_reference,
            oxc_ast::ast::TSModuleReference::ExternalModuleReference(_)
        ) {
            self.uses.dynamic_code = true;
        }
        walk::walk_ts_import_equals_declaration(self, it);
    }

    /// `typeof rows` in a type position runs nothing.
    fn visit_ts_type_query(&mut self, _it: &TSTypeQuery<'a>) {}

    /// A type name (`Array<string>`, `Record<string, Object>`) runs nothing.
    fn visit_ts_type_name(&mut self, _it: &oxc_ast::ast::TSTypeName<'a>) {}

    fn visit_for_of_statement(&mut self, it: &ForOfStatement<'a>) {
        self.visit_loop_left(&it.left);
        if !self.iterates(&it.right) {
            self.visit_expression(&it.right);
        }
        self.visit_statement(&it.body);
    }

    fn visit_for_in_statement(&mut self, it: &ForInStatement<'a>) {
        self.visit_loop_left(&it.left);
        if !self.iterates(&it.right) {
            self.visit_expression(&it.right);
        }
        self.visit_statement(&it.body);
    }

    fn visit_if_statement(&mut self, it: &IfStatement<'a>) {
        // `if (todo)` reads `todo` and nothing else.
        if bare_condition(&it.test).is_none() {
            self.visit_expression(&it.test);
        }
        self.visit_statement(&it.consequent);
        if let Some(alternate) = &it.alternate {
            self.visit_statement(alternate);
        }
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        // `Array(3)`, `Object(value)` call the constructor.
        self.names_constructor(&it.callee);
        if matches!(runtime_expression(&it.callee), Expression::Identifier(callee) if callee.name == "expect")
        {
            for argument in &it.arguments {
                let compared = match argument.as_expression().map(runtime_expression) {
                    Some(Expression::CallExpression(call)) => runtime_expression(&call.callee),
                    Some(other) => other,
                    None => continue,
                };
                let Some(member) = compared.as_member_expression() else {
                    continue;
                };
                let only_compared = match argument.as_expression().map(runtime_expression) {
                    Some(Expression::CallExpression(_)) => {
                        member.static_property_name() == Some("getPrototypeOf")
                            && matches!(runtime_expression(member.object()), Expression::Identifier(object) if object.name == "Object")
                    }
                    _ => {
                        member_root(member).is_some()
                            && chain_links(member)
                                .is_some_and(|links| !links.contains(&"stubGlobal"))
                    }
                };
                if only_compared {
                    self.uses.compared_only.insert(member.span().start);
                }
            }
        }
        // `globalThis.eval(...)`, `window.Object.assign(...)`.
        if let Some(callee) = runtime_expression(&it.callee).as_member_expression()
            && member_root(callee).is_some_and(|(root, _)| GLOBAL_OBJECTS.contains(&root))
            && !global_member_is_ordinary(callee)
        {
            self.uses.dynamic_code = true;
        }
        if let Expression::StaticMemberExpression(member) = runtime_expression(&it.callee) {
            let names_only = match member.property.name.as_str() {
                // `expect.any(Object)` and `expect(x).toBeInstanceOf(Array)`
                // name the constructor and do nothing else with it.
                "any" => {
                    matches!(runtime_expression(&member.object), Expression::Identifier(object) if object.name == "expect")
                }
                "toBeInstanceOf" => hangs_off_expect(&member.object),
                _ => false,
            };
            if names_only {
                for argument in &it.arguments {
                    if let Some(expression) = argument.as_expression() {
                        self.names_constructor(expression);
                    }
                }
            }
            // `vi.stubGlobal("fetch", mock)` replaces an ordinary global;
            // any other use of `stubGlobal` may replace a built-in.
            if member.property.name == "stubGlobal"
                && matches!(
                    it.arguments.first().and_then(|first| first.as_expression()).map(runtime_expression),
                    Some(Expression::StringLiteral(name))
                        if !TRUSTED_GLOBALS.contains(&name.value.as_str())
                            && !GLOBAL_OBJECTS.contains(&name.value.as_str())
                            && !matches!(name.value.as_str(), "eval" | "Function" | "Reflect")
                )
            {
                self.visit_expression(&member.object);
                for argument in &it.arguments {
                    self.visit_argument(argument);
                }
                return;
            }
            if reaches_a_builtin_unnamed(member.property.name.as_str())
                && !self.uses.compared_only.contains(&member.span.start)
            {
                self.uses.dynamic_code = true;
            }
        }
        // `Object.keys(table).length`: the enumeration is a fresh array of
        // the same elements.
        if let Some((_, argument)) = object_enumeration(it)
            && let Expression::Identifier(identifier) = runtime_expression(argument)
        {
            self.entry(identifier.name.as_str()).contents_reached = true;
            return;
        }
        // A callee known to leave its argument's own entries alone: the
        // elements are handed on, the container is not changed.
        // Only with the one argument: a `JSON.stringify` replacer or an
        // `Array.from` mapper is handed the container again.
        if it.arguments.len() == 1 && callee_only_reads_arguments(&it.callee) {
            self.visit_expression(&it.callee);
            let console = matches!(
                runtime_expression(&it.callee)
                    .as_member_expression()
                    .and_then(member_root),
                Some(("console", _))
            );
            for argument in &it.arguments {
                match argument.as_expression().map(runtime_expression) {
                    Some(Expression::Identifier(identifier)) => {
                        if console {
                            self.uses
                                .console_arguments
                                .push(identifier.name.to_string());
                        }
                        self.entry(identifier.name.as_str()).contents_reached = true;
                    }
                    _ => self.visit_argument(argument),
                }
            }
            return;
        }
        if let Expression::StaticMemberExpression(member) = runtime_expression(&it.callee)
            && let Expression::Identifier(root) = runtime_expression(&member.object)
        {
            let method = member.property.name.as_str();
            let uses = self.entry(root.name.as_str());
            uses.methods_called = true;
            if method == "forEach" {
                uses.iterations += 1;
                // A callback this pass cannot read, or one that also takes
                // the index, may reach other rows; one that can name the
                // array may empty it.
                if !inline_callback_takes_one_parameter(it) {
                    uses.contents_reached = true;
                }
                if !callback_cannot_reach_the_array(it, 2) {
                    uses.container_touched = true;
                }
            } else if CALLBACK_METHODS.contains(&method) {
                uses.contents_reached = true;
                let own = if method.starts_with("reduce") { 3 } else { 2 };
                if !callback_cannot_reach_the_array(it, own) {
                    uses.container_touched = true;
                }
            } else if ELEMENT_METHODS.contains(&method) || GROWING_METHODS.contains(&method) {
                uses.contents_reached = true;
            } else if !READ_ONLY_METHODS.contains(&method) {
                uses.container_touched = true;
                uses.contents_reached = true;
            }
            self.visit_arguments(&it.arguments);
            return;
        }
        // Any other member callee: a computed method name or a deeper chain.
        if let Some(member) = runtime_expression(&it.callee).as_member_expression()
            && self.calls_member(member)
        {
            self.visit_member_expression(member);
            self.visit_arguments(&it.arguments);
            return;
        }
        walk::walk_call_expression(self, it);
    }

    fn visit_tagged_template_expression(
        &mut self,
        it: &oxc_ast::ast::TaggedTemplateExpression<'a>,
    ) {
        if let Some(member) = runtime_expression(&it.tag).as_member_expression() {
            self.calls_member(member);
        }
        walk::walk_tagged_template_expression(self, it);
    }

    /// `[...rows, extra]` copies the elements out and leaves `rows` alone.
    fn visit_spread_element(&mut self, it: &oxc_ast::ast::SpreadElement<'a>) {
        if let Expression::Identifier(identifier) = runtime_expression(&it.argument) {
            self.entry(identifier.name.as_str()).contents_reached = true;
        } else {
            walk::walk_spread_element(self, it);
        }
    }

    fn visit_member_expression(&mut self, it: &MemberExpression<'a>) {
        // `x.constructor`, `x.__proto__` and `Object.getPrototypeOf(x)` reach
        // a built-in without naming it; `vi.stubGlobal` read as a value
        // replaces globals out of sight.
        let compared = self.writing == 0 && self.uses.compared_only.contains(&it.span().start);
        let mut link = (!compared).then_some(it);
        while let Some(member) = link {
            if member
                .static_property_name()
                .is_some_and(reaches_a_builtin_unnamed)
            {
                self.uses.dynamic_code = true;
            }
            link = runtime_expression(member.object()).as_member_expression();
        }
        let Some((root, depth)) = member_root(it) else {
            walk::walk_member_expression(self, it);
            return;
        };
        let writing = self.writing > 0;
        // `Object.entries = ...` replaces a built-in the rules trust, and
        // `Array.prototype` hands out the object every array inherits from.
        if TRUSTED_GLOBALS.contains(&root) && (writing || reaches_prototype(it, writing)) {
            self.uses.distrust(root);
        }
        if GLOBAL_OBJECTS.contains(&root) && !global_member_is_ordinary(it) {
            self.uses.dynamic_code = true;
        }
        let reads_length = depth == 1 && it.static_property_name() == Some("length");
        let uses = self.entry(root);
        if writing {
            // `rows.length = 0`, `rows[0] = x`, `delete table.key`, and one
            // level down too: `rows[0][0] = 3` changes the table as written
            // as much as `rows[0] = [3]` does (#22733).
            uses.container_touched = true;
            uses.contents_reached = true;
        } else if !reads_length {
            uses.contents_reached = true;
        }
        // Index expressions along the chain are ordinary reads.
        let outer = std::mem::take(&mut self.writing);
        let mut link = Some(it);
        while let Some(member) = link {
            if let MemberExpression::ComputedMemberExpression(computed) = member {
                self.visit_expression(&computed.expression);
            }
            link = runtime_expression(member.object()).as_member_expression();
        }
        self.writing = outer;
    }

    fn visit_assignment_expression(&mut self, it: &oxc_ast::ast::AssignmentExpression<'a>) {
        self.writing += 1;
        self.visit_assignment_target(&it.left);
        self.writing -= 1;
        self.visit_expression(&it.right);
    }

    fn visit_update_expression(&mut self, it: &UpdateExpression<'a>) {
        self.writing += 1;
        walk::walk_update_expression(self, it);
        self.writing -= 1;
    }

    fn visit_unary_expression(&mut self, it: &UnaryExpression<'a>) {
        if it.operator == UnaryOperator::Delete {
            self.writing += 1;
            walk::walk_unary_expression(self, it);
            self.writing -= 1;
        } else if it.operator == UnaryOperator::Typeof
            && matches!(runtime_expression(&it.argument), Expression::Identifier(_))
        {
            // `typeof window` reads nothing.
        } else {
            walk::walk_unary_expression(self, it);
        }
    }
}

/// Whether `statement` can leave the statement list it sits in before the
/// next statement runs: a `return`, or a `continue`/`break` that targets a
/// loop outside the statement. Function bodies are not entered, since a
/// `return` there leaves only that function.
pub(crate) fn may_exit_early(statement: &Statement<'_>) -> bool {
    exits(statement, false, false, &mut Vec::new())
}

/// Whether the body of a loop can end the loop before its last row: a
/// `break` that targets it, any labeled jump, or a `return`. A plain
/// `continue` only ends one pass. A loop that can end early does not bind
/// its names to every row of its table.
pub(crate) fn may_leave_loop(body: &Statement<'_>) -> bool {
    leaves(body, false)
}

fn leaves(statement: &Statement<'_>, nested: bool) -> bool {
    let any = |statements: &[Statement<'_>], nested: bool| {
        statements.iter().any(|statement| leaves(statement, nested))
    };
    match statement {
        Statement::ReturnStatement(_) => true,
        Statement::ContinueStatement(statement) => statement.label.is_some(),
        Statement::BreakStatement(statement) => statement.label.is_some() || !nested,
        Statement::BlockStatement(block) => any(&block.body, nested),
        Statement::IfStatement(statement) => {
            leaves(&statement.consequent, nested)
                || statement
                    .alternate
                    .as_ref()
                    .is_some_and(|alternate| leaves(alternate, nested))
        }
        Statement::LabeledStatement(statement) => leaves(&statement.body, nested),
        Statement::TryStatement(statement) => {
            any(&statement.block.body, nested)
                || statement
                    .handler
                    .as_ref()
                    .is_some_and(|handler| any(&handler.body.body, nested))
                || statement
                    .finalizer
                    .as_ref()
                    .is_some_and(|finalizer| any(&finalizer.body, nested))
        }
        Statement::ForStatement(statement) => leaves(&statement.body, true),
        Statement::ForInStatement(statement) => leaves(&statement.body, true),
        Statement::ForOfStatement(statement) => leaves(&statement.body, true),
        Statement::WhileStatement(statement) => leaves(&statement.body, true),
        Statement::DoWhileStatement(statement) => leaves(&statement.body, true),
        Statement::SwitchStatement(statement) => statement
            .cases
            .iter()
            .any(|case| any(&case.consequent, true)),
        _ => false,
    }
}

/// `labels` holds the labels of the statements being inspected: a labeled
/// `break` or `continue` that targets one of them stays inside, so
/// `done: { break done; }` lets the next statement run (review of #19085).
fn exits<'s>(
    statement: &'s Statement<'_>,
    in_loop: bool,
    in_switch: bool,
    labels: &mut Vec<&'s str>,
) -> bool {
    fn any<'s>(
        statements: &'s [Statement<'_>],
        in_loop: bool,
        in_switch: bool,
        labels: &mut Vec<&'s str>,
    ) -> bool {
        statements
            .iter()
            .any(|statement| exits(statement, in_loop, in_switch, labels))
    }
    match statement {
        Statement::ReturnStatement(_) => true,
        Statement::ContinueStatement(statement) => match &statement.label {
            Some(label) => !labels.contains(&label.name.as_str()),
            None => !in_loop,
        },
        Statement::BreakStatement(statement) => match &statement.label {
            Some(label) => !labels.contains(&label.name.as_str()),
            None => !(in_loop || in_switch),
        },
        Statement::BlockStatement(block) => any(&block.body, in_loop, in_switch, labels),
        Statement::IfStatement(statement) => {
            exits(&statement.consequent, in_loop, in_switch, labels)
                || statement
                    .alternate
                    .as_ref()
                    .is_some_and(|alternate| exits(alternate, in_loop, in_switch, labels))
        }
        Statement::LabeledStatement(statement) => {
            labels.push(statement.label.name.as_str());
            let exits = exits(&statement.body, in_loop, in_switch, labels);
            labels.pop();
            exits
        }
        Statement::TryStatement(statement) => {
            any(&statement.block.body, in_loop, in_switch, labels)
                || statement
                    .handler
                    .as_ref()
                    .is_some_and(|handler| any(&handler.body.body, in_loop, in_switch, labels))
                || statement
                    .finalizer
                    .as_ref()
                    .is_some_and(|finalizer| any(&finalizer.body, in_loop, in_switch, labels))
        }
        Statement::ForStatement(statement) => exits(&statement.body, true, in_switch, labels),
        Statement::ForInStatement(statement) => exits(&statement.body, true, in_switch, labels),
        Statement::ForOfStatement(statement) => exits(&statement.body, true, in_switch, labels),
        Statement::WhileStatement(statement) => exits(&statement.body, true, in_switch, labels),
        Statement::DoWhileStatement(statement) => exits(&statement.body, true, in_switch, labels),
        Statement::SwitchStatement(statement) => statement
            .cases
            .iter()
            .any(|case| any(&case.consequent, in_loop, true, labels)),
        _ => false,
    }
}
