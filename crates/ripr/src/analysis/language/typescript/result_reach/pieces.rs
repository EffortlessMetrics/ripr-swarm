//! What one version of a function can build its text result from.
//!
//! The answer is an over-estimate: conditions, order and counts are ignored,
//! and a text that passes through anything but `+`, a template or a read is
//! kept only as its set of characters. A value the reader does not know makes
//! the whole answer `None`.

mod names;

use super::super::*;
use names::{Member, Scope, Source, scope_of};
use oxc_ast::ast::{
    Argument, ArrayExpressionElement, BinaryOperator, CallExpression, ObjectPropertyKind,
    PropertyKey, PropertyKind, UnaryOperator,
};
use std::collections::BTreeSet;
use std::rc::Rc;

/// Reads of a larger module stop here.
const MAX_STEPS: usize = 4_000;

/// A call of the owner in an assertion: its arguments and the expected value,
/// as the test spells them.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct AssertedCall {
    pub(super) arguments: Vec<String>,
    pub(super) expected: String,
    /// Keep a direct equality and a promise check distinct even when
    /// both spell the same arguments and expected value.
    pub(super) settles_subject: bool,
    pub(super) result: whole_owner_value::CallResult,
}

/// Whether `name` of this module can return the expected text for each call.
/// `None` when the reader does not know. `lines` holds the lines the function
/// must start on, when they are known for this version.
pub(super) fn can_give(
    file: &Path,
    source: &str,
    (name, lines): (&str, Option<std::ops::RangeInclusive<usize>>),
    calls: &[AssertedCall],
) -> Vec<Option<bool>> {
    let name = name.to_string();
    let asserted = calls.to_vec();
    parse_on_worker(file, source, move |file, source, allocator| {
        let kind = source_type_for(file);
        let parsed = Parser::new(allocator, source, kind).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let module = Rc::new(names::module_scope(&parsed.program));
        let function = names::function_named(&module, &name)?;
        if let Some(lines) = lines {
            let start = source.get(..function.start())?.matches('\n').count() + 1;
            if !lines.contains(&start) {
                return None;
            }
        }
        let owner = Rc::new(scope_of(function, None));
        let literal = |text: &str| {
            Parser::new(allocator, allocator.alloc_str(text), kind)
                .parse_expression()
                .ok()
        };
        let read = |call: &AssertedCall| {
            let Expression::StringLiteral(expected) =
                literal(&call.expected)?.into_inner_expression()
            else {
                return None;
            };
            let arguments: Vec<Expression<'_>> = call
                .arguments
                .iter()
                .map(|argument| literal(argument))
                .collect::<Option<_>>()?;
            let mut reader = Reader {
                module: Rc::clone(&module),
                owner: Rc::clone(&owner),
                arguments: &arguments,
                result: Pieces::default(),
                seen: BTreeSet::new(),
                containers: false,
                steps: 0,
            };
            // Every argument must be a literal, also one that no text comes
            // from: a function handed in could do anything.
            for argument in &arguments {
                reader.argument(argument, KEYS)?;
            }
            reader.result = Pieces::default();
            reader.seen.clear();
            reader.containers = false;
            reader.returns(&owner, WHOLE)?;
            Some(reader.result.can_spell(&expected.value))
        };
        Some(asserted.iter().map(read).collect())
    })
    .ok()
    .flatten()
    .unwrap_or_else(|| vec![None; calls.len()])
}

/// The parts of a result.
#[derive(Default)]
struct Pieces {
    /// Texts that stand in the result whole.
    texts: BTreeSet<String>,
    /// Characters of texts that may be cut, joined or recased.
    characters: BTreeSet<char>,
}

impl Pieces {
    fn can_spell(&self, expected: &str) -> bool {
        let mut reached = vec![false; expected.len() + 1];
        reached[0] = true;
        for (at, character) in expected.char_indices() {
            if !reached[at] {
                continue;
            }
            if character
                .to_lowercase()
                .all(|character| self.characters.contains(&character))
            {
                reached[at + character.len_utf8()] = true;
            }
            for text in &self.texts {
                if !text.is_empty() && expected[at..].starts_with(text.as_str()) {
                    reached[at + text.len()] = true;
                }
            }
        }
        reached[expected.len()]
    }
}

/// How a value reaches the result.
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Use {
    /// It may be cut, joined or recased on the way.
    cut: bool,
    /// The names of its properties may become text.
    keys: bool,
}

const WHOLE: Use = Use {
    cut: false,
    keys: false,
};
const CUT: Use = Use {
    cut: true,
    keys: false,
};
const KEYS: Use = Use {
    cut: true,
    keys: true,
};

struct Reader<'r, 'a> {
    module: Rc<Scope<'a>>,
    owner: Rc<Scope<'a>>,
    arguments: &'r [Expression<'a>],
    result: Pieces,
    /// Values already read: start and end, scope, and use.
    seen: BTreeSet<(u32, u32, u32, Use)>,
    /// An object or array took part, so writes to members count.
    containers: bool,
    steps: usize,
}

impl<'a> Reader<'_, 'a> {
    fn returns(&mut self, scope: &Rc<Scope<'a>>, how: Use) -> Option<()> {
        if scope.unreadable {
            return None;
        }
        if scope.has_block {
            // The end of the block, or a bare `return`.
            self.words(&["undefined"], how);
        }
        for returned in &scope.returns {
            self.value(returned, scope, how)?;
        }
        Some(())
    }

    fn text(&mut self, text: &str, how: Use) {
        if how.cut {
            self.result
                .characters
                .extend(text.chars().flat_map(char::to_lowercase));
            if !text.is_ascii() {
                // `"ß".toUpperCase()` is `SS`.
                self.result.characters.extend('a'..='z');
            }
        } else {
            self.result.texts.insert(text.to_string());
        }
    }

    fn words(&mut self, words: &[&str], how: Use) {
        for word in words {
            self.text(word, WHOLE);
            if how.cut {
                self.text(word, how);
            }
        }
    }

    fn number(&mut self, how: Use) {
        self.words(&["NaN", "Infinity"], how);
        self.text("0123456789.-+e", CUT);
    }

    /// A position, a length or a count.
    fn position(&mut self) {
        self.text("0123456789", CUT);
    }

    /// What reading a member gives besides a part of the object: nothing, a
    /// `length` or `index`, or a flag of a pattern.
    fn member(&mut self, how: Use) {
        self.words(&["undefined", "true", "false"], how);
        self.position();
    }

    fn truth(&mut self, how: Use) {
        self.words(&["true", "false"], how);
    }

    /// Every value `expression` can have, as text.
    fn value(
        &mut self,
        expression: &'a Expression<'a>,
        scope: &Rc<Scope<'a>>,
        how: Use,
    ) -> Option<()> {
        self.steps += 1;
        if self.steps > MAX_STEPS {
            return None;
        }
        let expression = expression.get_inner_expression();
        let span = expression.span();
        if !self.seen.insert((span.start, span.end, scope.id, how)) {
            return Some(());
        }
        if how.keys {
            // The positions of a text or an array are its property names.
            self.position();
        }
        match expression {
            Expression::StringLiteral(literal) => self.text(&literal.value, how),
            Expression::TemplateLiteral(template) => {
                for quasi in &template.quasis {
                    self.text(quasi.value.cooked.as_ref()?, how);
                }
                for part in &template.expressions {
                    self.value(part, scope, how)?;
                }
            }
            Expression::NumericLiteral(_) => self.number(how),
            Expression::BooleanLiteral(_) => self.truth(how),
            Expression::NullLiteral(_) => self.words(&["null"], how),
            Expression::RegExpLiteral(pattern) => {
                self.text(&pattern.regex.pattern.text, CUT);
                self.text("/dgimsuvy", CUT);
            }
            Expression::Identifier(name) => self.name(&name.name, scope, how)?,
            Expression::BinaryExpression(binary) => match binary.operator {
                BinaryOperator::Addition => {
                    // The sum of two numbers is another number.
                    if self.may_be_number(&binary.left) && self.may_be_number(&binary.right) {
                        self.number(how);
                    }
                    self.value(&binary.left, scope, how)?;
                    self.value(&binary.right, scope, how)?;
                }
                operator if operator.is_arithmetic() || operator.is_bitwise() => self.number(how),
                _ => self.truth(how),
            },
            Expression::UnaryExpression(unary) => match unary.operator {
                UnaryOperator::Typeof => self.words(
                    &[
                        "string",
                        "number",
                        "boolean",
                        "undefined",
                        "object",
                        "function",
                        "symbol",
                        "bigint",
                    ],
                    how,
                ),
                UnaryOperator::Void => self.words(&["undefined"], how),
                UnaryOperator::LogicalNot | UnaryOperator::Delete => self.truth(how),
                _ => self.number(how),
            },
            Expression::UpdateExpression(_) => self.number(how),
            Expression::ConditionalExpression(choice) => {
                let known = names::literal_truth(&choice.test);
                if known != Some(false) {
                    self.value(&choice.consequent, scope, how)?;
                }
                if known != Some(true) {
                    self.value(&choice.alternate, scope, how)?;
                }
            }
            Expression::LogicalExpression(choice) => {
                self.value(&choice.left, scope, how)?;
                self.value(&choice.right, scope, how)?;
            }
            Expression::SequenceExpression(sequence) => {
                self.value(sequence.expressions.last()?, scope, how)?;
            }
            Expression::ArrayExpression(array) => {
                self.container(how)?;
                self.text(",", how);
                for element in &array.elements {
                    match element {
                        ArrayExpressionElement::Elision(_) => {}
                        // A spread string gives its characters.
                        ArrayExpressionElement::SpreadElement(spread) => {
                            self.value(&spread.argument, scope, Use { cut: true, ..how })?;
                        }
                        element => self.value(element.as_expression()?, scope, how)?,
                    }
                }
            }
            Expression::ObjectExpression(object) => {
                self.container(how)?;
                self.words(&["[object Object]"], how);
                for property in &object.properties {
                    match property {
                        ObjectPropertyKind::SpreadProperty(spread) => {
                            self.value(&spread.argument, scope, how)?;
                        }
                        ObjectPropertyKind::ObjectProperty(property) => {
                            if property.kind != PropertyKind::Init {
                                return None;
                            }
                            self.value(&property.value, scope, how)?;
                            if how.keys {
                                self.key(&property.key, scope)?;
                            }
                        }
                    }
                }
            }
            Expression::StaticMemberExpression(member) => match member.property.name.as_str() {
                name if names::leaves_the_value(name) => return None,
                "length" => {
                    // An object may hold anything under this name.
                    if self.known(&member.object, scope)? {
                        self.value(&member.object, scope, how)?;
                    }
                    self.number(how);
                }
                _ => {
                    self.member(how);
                    self.value(&member.object, scope, how)?;
                }
            },
            Expression::ComputedMemberExpression(member) => {
                if member
                    .static_property_name()
                    .is_some_and(|name| names::leaves_the_value(&name))
                {
                    return None;
                }
                self.member(how);
                self.value(&member.object, scope, Use { cut: true, ..how })?;
            }
            Expression::ChainExpression(chain) => match &chain.expression {
                oxc_ast::ast::ChainElement::CallExpression(call) => self.call(call, scope, how)?,
                chain => {
                    let member = chain.as_member_expression()?;
                    if member
                        .static_property_name()
                        .is_some_and(names::leaves_the_value)
                    {
                        return None;
                    }
                    self.member(how);
                    let cut = how.cut || member.is_computed();
                    self.value(member.object(), scope, Use { cut, ..how })?;
                }
            },
            Expression::CallExpression(call) => self.call(call, scope, how)?,
            // An assignment or any other form may stand for more than its
            // text shows.
            _ => return None,
        }
        Some(())
    }

    /// A number, or a value that may hold one.
    fn may_be_number(&self, expression: &'a Expression<'a>) -> bool {
        match expression.get_inner_expression() {
            Expression::StringLiteral(_) | Expression::TemplateLiteral(_) => false,
            Expression::BinaryExpression(binary) if binary.operator == BinaryOperator::Addition => {
                self.may_be_number(&binary.left) && self.may_be_number(&binary.right)
            }
            _ => true,
        }
    }

    fn key(&mut self, key: &'a PropertyKey<'a>, scope: &Rc<Scope<'a>>) -> Option<()> {
        match key {
            PropertyKey::StaticIdentifier(name) => self.text(&name.name, CUT),
            key => self.value(key.as_expression()?, scope, CUT)?,
        }
        Some(())
    }

    /// What the module writes to members, once an object or array takes part.
    fn container(&mut self, how: Use) -> Option<()> {
        if self.containers && !how.cut && !how.keys {
            return Some(());
        }
        self.containers = true;
        let module = Rc::clone(&self.module);
        if module.hands_out_values || module.unreadable {
            return None;
        }
        for Member {
            key,
            value,
            function,
        } in &module.members
        {
            let scope = match function {
                None => Rc::clone(&module),
                Some(id) if *id == self.owner.id => Rc::clone(&self.owner),
                Some(_) => return None,
            };
            if how.keys {
                self.text((*key)?, CUT);
            }
            self.value(value, &scope, how)?;
        }
        Some(())
    }

    fn name(&mut self, name: &str, scope: &Rc<Scope<'a>>, how: Use) -> Option<()> {
        let mut found = false;
        for scope in self.scopes(scope) {
            if scope.functions.contains_key(name) {
                return None;
            }
            // Only the module can hold a form this reader does not follow here:
            // the other scopes were refused before.
            if scope.unreadable && scope.names.contains_key(name) {
                return None;
            }
            let containers = std::mem::take(&mut self.containers);
            for source in scope.names.get(name).into_iter().flatten() {
                self.source(source, &scope, how)?;
            }
            // Other code may put anything into an object it can get at.
            if self.containers && scope.id == 0 && scope.shared.contains(name) {
                return None;
            }
            self.containers |= containers;
            // A name that is only assigned here, or declared by a block, may
            // also be one from further out.
            found |= scope.declared.contains(name);
            if scope.settled.contains(name) {
                break;
            }
        }
        match name {
            _ if found => self.words(&["undefined"], how),
            "undefined" => self.words(&["undefined"], how),
            "NaN" | "Infinity" => self.number(how),
            _ => return None,
        }
        Some(())
    }

    /// The scope, the ones around it, and the module.
    fn scopes(&self, scope: &Rc<Scope<'a>>) -> Vec<Rc<Scope<'a>>> {
        let mut scopes = vec![Rc::clone(scope)];
        while let Some(outer) = scopes.last().and_then(|scope| scope.outer.clone()) {
            scopes.push(outer);
        }
        if scopes.last().is_some_and(|scope| scope.id != 0) {
            scopes.push(Rc::clone(&self.module));
        }
        scopes
    }

    fn source(&mut self, source: &Source<'a>, scope: &Rc<Scope<'a>>, how: Use) -> Option<()> {
        match *source {
            Source::Value { value, cut } => {
                let cut = how.cut || cut;
                self.value(value, scope, Use { cut, ..how })
            }
            Source::Keys(value) => self.value(value, scope, KEYS),
            Source::Number => {
                self.number(how);
                Some(())
            }
            Source::Parameter(index) => {
                if scope.id != self.owner.id {
                    // The arguments were read where the function is called.
                    return (!how.keys).then_some(());
                }
                match self.arguments.get(index) {
                    Some(argument) => self.argument(argument, how),
                    None => Some(()),
                }
            }
            Source::Member => {
                self.member(how);
                Some(())
            }
            Source::Unknown => None,
        }
    }

    /// One literal argument of the asserted call.
    fn argument(&mut self, argument: &Expression<'a>, how: Use) -> Option<()> {
        if how.keys {
            self.position();
        }
        match argument.get_inner_expression() {
            Expression::StringLiteral(literal) if literal.value.is_ascii() => {
                self.text(&literal.value, how);
            }
            Expression::TemplateLiteral(template)
                if template.expressions.is_empty() && template.quasis.len() == 1 =>
            {
                let text = template.quasis.first()?.value.cooked.as_ref()?;
                if !text.is_ascii() {
                    return None;
                }
                self.text(text, how);
            }
            Expression::NumericLiteral(_) => self.number(how),
            Expression::UnaryExpression(unary)
                if unary.operator == UnaryOperator::UnaryNegation
                    && matches!(unary.argument, Expression::NumericLiteral(_)) =>
            {
                self.number(how);
            }
            Expression::BooleanLiteral(_) => self.truth(how),
            Expression::NullLiteral(_) => self.words(&["null"], how),
            Expression::Identifier(name) if name.name == "undefined" => {
                self.words(&["undefined"], how);
            }
            Expression::ArrayExpression(array) => {
                self.container(how)?;
                self.text(",", how);
                for element in &array.elements {
                    self.argument(element.as_expression()?, how)?;
                }
            }
            Expression::ObjectExpression(object) => {
                self.container(how)?;
                self.words(&["[object Object]"], how);
                for property in &object.properties {
                    let ObjectPropertyKind::ObjectProperty(property) = property else {
                        return None;
                    };
                    if property.kind != PropertyKind::Init || property.computed {
                        return None;
                    }
                    self.argument(&property.value, how)?;
                    if how.keys {
                        self.text(&property.key.static_name()?, CUT);
                    }
                }
            }
            _ => return None,
        }
        Some(())
    }

    /// Reads a value without adding its text: whether an object or array takes
    /// part in it.
    fn known(&mut self, expression: &'a Expression<'a>, scope: &Rc<Scope<'a>>) -> Option<bool> {
        let result = std::mem::take(&mut self.result);
        let seen = self.seen.clone();
        let containers = std::mem::take(&mut self.containers);
        let known = self.value(expression, scope, CUT);
        self.result = result;
        self.seen = seen;
        let holds = std::mem::replace(&mut self.containers, containers);
        known.map(|()| holds)
    }

    fn call(
        &mut self,
        call: &'a CallExpression<'a>,
        scope: &Rc<Scope<'a>>,
        how: Use,
    ) -> Option<()> {
        let cut = Use { cut: true, ..how };
        match call.callee.get_inner_expression() {
            Expression::Identifier(callee) if self.is_global(&callee.name, scope) => {
                match callee.name.as_str() {
                    "String" => self.arguments(call, scope, how)?,
                    "Number" | "parseInt" | "parseFloat" => self.number(how),
                    "Boolean" | "isNaN" | "isFinite" => self.truth(how),
                    "encodeURIComponent" | "encodeURI" => {
                        self.arguments(call, scope, CUT)?;
                        self.text("%0123456789abcdef", CUT);
                    }
                    _ => return None,
                }
            }
            callee @ (Expression::Identifier(_)
            | Expression::LogicalExpression(_)
            | Expression::ConditionalExpression(_)
            | Expression::FunctionExpression(_)
            | Expression::ArrowFunctionExpression(_)) => {
                let mut functions = Vec::new();
                self.functions(callee, scope, &mut functions, 0)?;
                self.arguments(call, scope, CUT)?;
                for function in functions {
                    match function {
                        Callee::Here(function, outer) => {
                            // The owner may read the property names of any
                            // argument, also of one it hands to itself.
                            if function.id() == self.owner.id {
                                self.arguments(call, scope, KEYS)?;
                            }
                            let inner = Rc::new(scope_of(function, outer));
                            // Its text is `[object Promise]`.
                            if inner.asynchronous {
                                return None;
                            }
                            self.returns(&inner, how)?;
                        }
                        Callee::Encodes => self.text("%0123456789abcdef", CUT),
                        Callee::Stringifies => {
                            for argument in &call.arguments {
                                self.value(argument.as_expression()?, scope, KEYS)?;
                            }
                            self.written_as_json();
                        }
                        Callee::Text => {}
                    }
                }
            }
            Expression::StaticMemberExpression(member) => {
                let method = member.property.name.as_str();
                if let Expression::Identifier(object) = member.object.get_inner_expression()
                    && self.is_global(&object.name, scope)
                {
                    match (object.name.as_str(), method) {
                        ("Math", _) | ("Date", "now") => self.number(how),
                        ("Array", "isArray")
                        | ("Number", "isInteger" | "isFinite" | "isNaN" | "isSafeInteger") => {
                            self.truth(how);
                        }
                        ("Object", "keys" | "entries" | "values") => {
                            self.container(how)?;
                            self.text(",", CUT);
                            self.arguments(call, scope, KEYS)?;
                        }
                        ("Array", "from") if call.arguments.len() == 1 => {
                            self.container(how)?;
                            self.text(",", CUT);
                            self.arguments(call, scope, cut)?;
                        }
                        ("JSON", "stringify") if call.arguments.len() == 1 => {
                            self.arguments(call, scope, KEYS)?;
                            self.written_as_json();
                        }
                        _ => return None,
                    }
                    return Some(());
                }
                match method {
                    "toString" | "valueOf" if call.arguments.is_empty() => {
                        self.value(&member.object, scope, how)?;
                    }
                    // Nothing this reader accepts is a `Date`, so these throw.
                    "toUTCString" | "toISOString" | "toDateString" | "toTimeString" => {
                        self.known(&member.object, scope)?;
                    }
                    "concat" | "join" => {
                        self.text(",", how);
                        self.value(&member.object, scope, how)?;
                        self.arguments(call, scope, how)?;
                    }
                    "filter" | "reverse" | "sort" | "flat" => {
                        self.value(&member.object, scope, how)?;
                    }
                    "includes" | "startsWith" | "endsWith" | "test" | "has" | "some" | "every"
                    | "hasOwnProperty" => {
                        self.known(&member.object, scope)?;
                        self.truth(how);
                    }
                    "indexOf" | "lastIndexOf" | "search" | "charCodeAt" | "codePointAt"
                    | "localeCompare" | "findIndex" | "getTime" | "toFixed" | "push"
                    | "unshift" => {
                        self.known(&member.object, scope)?;
                        self.number(how);
                    }
                    "toLowerCase" | "toUpperCase" | "trim" | "trimStart" | "trimEnd" | "slice"
                    | "substring" | "substr" | "charAt" | "at" | "split" | "repeat" | "pop"
                    | "shift" | "find" | "replace" | "replaceAll" | "padStart" | "padEnd"
                    | "match" | "exec" => {
                        self.words(&["undefined", "null"], how);
                        if matches!(method, "split" | "match" | "exec") {
                            // A new list, which the module may fill.
                            self.container(how)?;
                            self.text(",", CUT);
                        }
                        if how.keys && matches!(method, "match" | "exec") {
                            // The other property names of a match. The groups
                            // are named by the pattern.
                            self.words(&["index", "input", "groups", "indices"], CUT);
                            self.arguments(call, scope, CUT)?;
                        }
                        self.value(&member.object, scope, cut)?;
                        // The separator, index or predicate does not reach
                        // the text; the other arguments may.
                        let from = match method {
                            "replace" | "replaceAll" | "padStart" | "padEnd" => 1,
                            "exec" => 0,
                            _ => call.arguments.len(),
                        };
                        if method.starts_with("pad") {
                            self.text(" ", CUT);
                        }
                        for argument in call.arguments.iter().skip(from) {
                            self.value(argument.as_expression()?, scope, cut)?;
                        }
                    }
                    _ => return None,
                }
            }
            _ => return None,
        }
        Some(())
    }

    /// `NaN` and `Infinity` are written as `null`, and a character that has no
    /// short escape as `\u001a`.
    fn written_as_json(&mut self) {
        self.words(&["null"], CUT);
        self.text("{}[]\":,\\ ntrbfu0123456789", CUT);
        if self.result.characters.iter().any(|character| {
            !character.is_ascii()
                || character.is_ascii_control()
                    && !matches!(character, '\u{8}' | '\t' | '\n' | '\u{c}' | '\r')
        }) {
            self.text("abcdef", CUT);
        }
    }

    fn arguments(
        &mut self,
        call: &'a CallExpression<'a>,
        scope: &Rc<Scope<'a>>,
        how: Use,
    ) -> Option<()> {
        for argument in &call.arguments {
            match argument {
                Argument::SpreadElement(spread) => {
                    self.value(&spread.argument, scope, Use { cut: true, ..how })?;
                }
                argument => self.value(argument.as_expression()?, scope, how)?,
            }
        }
        Some(())
    }

    fn is_global(&self, name: &str, scope: &Rc<Scope<'a>>) -> bool {
        !self
            .scopes(scope)
            .iter()
            .any(|scope| scope.names.contains_key(name) || scope.functions.contains_key(name))
    }

    /// Every function `callee` may stand for.
    fn functions(
        &self,
        callee: &'a Expression<'a>,
        scope: &Rc<Scope<'a>>,
        found: &mut Vec<Callee<'a>>,
        depth: usize,
    ) -> Option<()> {
        if depth > 8 {
            return None;
        }
        match callee.get_inner_expression() {
            Expression::Identifier(name) => {
                if self.is_global(&name.name, scope) {
                    found.push(match name.name.as_str() {
                        "encodeURIComponent" | "encodeURI" => Callee::Encodes,
                        "String" => Callee::Text,
                        _ => return None,
                    });
                    return Some(());
                }
                let mut declared = false;
                for scope in self.scopes(scope) {
                    if let Some(function) = scope.functions.get(name.name.as_str()) {
                        found.push(Callee::Here(*function, Some(Rc::clone(&scope))));
                    }
                    for source in scope.names.get(name.name.as_str()).into_iter().flatten() {
                        match source {
                            Source::Value { value, cut: false } => {
                                self.functions(value, &scope, found, depth + 1)?;
                            }
                            // No literal argument is a function.
                            Source::Parameter(_) if scope.id == self.owner.id => {}
                            Source::Member => {}
                            _ => return None,
                        }
                    }
                    declared |= scope.declared.contains(name.name.as_str())
                        || scope.functions.contains_key(name.name.as_str());
                    if scope.settled.contains(name.name.as_str()) {
                        return Some(());
                    }
                }
                // Next to the block that declares it, `String` is the global.
                (declared && !names::PLAIN_GLOBALS.contains(&name.name.as_str())).then_some(())
            }
            Expression::FunctionExpression(_) | Expression::ArrowFunctionExpression(_) => {
                found.push(Callee::Here(
                    names::function_of(callee)?,
                    Some(Rc::clone(scope)),
                ));
                Some(())
            }
            Expression::LogicalExpression(choice) => {
                self.functions(&choice.left, scope, found, depth + 1)?;
                self.functions(&choice.right, scope, found, depth + 1)
            }
            Expression::ConditionalExpression(choice) => {
                self.functions(&choice.consequent, scope, found, depth + 1)?;
                self.functions(&choice.alternate, scope, found, depth + 1)
            }
            Expression::StaticMemberExpression(member) => {
                self.member_function(&member.object, &member.property.name, scope, found)
            }
            Expression::ChainExpression(chain) => {
                let member = chain.expression.as_member_expression()?;
                let name = member.static_property_name()?;
                self.member_function(member.object(), name, scope, found)
            }
            _ => None,
        }
    }

    /// A method picked from an object: `JSON.stringify`, or a member of an
    /// argument, which is a literal and holds no function.
    fn member_function(
        &self,
        object: &'a Expression<'a>,
        method: &str,
        scope: &Rc<Scope<'a>>,
        found: &mut Vec<Callee<'a>>,
    ) -> Option<()> {
        let Expression::Identifier(name) = object.get_inner_expression() else {
            return None;
        };
        if name.name == "JSON" && method == "stringify" && self.is_global("JSON", scope) {
            found.push(Callee::Stringifies);
            return Some(());
        }
        self.only_arguments(object, scope, 0).then_some(())
    }

    fn only_arguments(
        &self,
        value: &'a Expression<'a>,
        scope: &Rc<Scope<'a>>,
        depth: usize,
    ) -> bool {
        if depth > 8 || scope.id != self.owner.id {
            return false;
        }
        match value.get_inner_expression() {
            Expression::Identifier(name) => {
                let name = name.name.as_str();
                if !scope.settled.contains(name)
                    && (self.module.names.contains_key(name)
                        || self.module.functions.contains_key(name))
                {
                    return false;
                }
                scope.names.get(name).is_some_and(|sources| {
                    sources.iter().all(|source| match source {
                        Source::Parameter(_) | Source::Member => true,
                        Source::Value { value, .. } => self.only_arguments(value, scope, depth + 1),
                        _ => false,
                    })
                })
            }
            Expression::ConditionalExpression(choice) => {
                self.only_arguments(&choice.consequent, scope, depth + 1)
                    && self.only_arguments(&choice.alternate, scope, depth + 1)
            }
            Expression::LogicalExpression(choice) => {
                self.only_arguments(&choice.left, scope, depth + 1)
                    && self.only_arguments(&choice.right, scope, depth + 1)
            }
            Expression::ObjectExpression(object) => object.properties.is_empty(),
            _ => false,
        }
    }
}

enum Callee<'a> {
    /// A function of this module, and the scope around it.
    Here(names::Function<'a>, Option<Rc<Scope<'a>>>),
    Encodes,
    Stringifies,
    /// `String`.
    Text,
}
