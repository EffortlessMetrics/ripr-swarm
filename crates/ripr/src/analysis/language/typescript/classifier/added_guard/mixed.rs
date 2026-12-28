//! Preserve an independent #12459 observation when a literal string
//! argument or nonnumeric result puts the call outside the Number reader.
//! Never use this proof to choose an input or create a repair packet.

use super::*;

pub(super) fn observer(
    guard: &Guard,
    module: &added_guard_witness::ChangedModule,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    setup: &assertions::Setup,
    alias_map: Option<&TsAliasMap>,
    root: &Path,
) -> Option<assertions::TestKey> {
    let mut headers = guard
        .sites
        .keys()
        .copied()
        .filter(|&line| guard.predicate(line));
    let line = headers.next()?;
    if headers.next().is_some() || guard.sites.len() > 2 {
        return None;
    }
    let source = owner.source_text.as_deref()?;
    let local = line.checked_sub(owner.source_start_line())?;
    let header = source.lines().nth(local)?;
    let mut live = candidates
        .iter()
        .copied()
        .filter(|candidate| {
            assertions::trusted(*candidate)
                && candidate.test.assertions.len() == 1
                && setup.allows(candidate.test)
        })
        .peekable();
    live.peek()?;
    let args = signature(owner, source, local)?;
    let live = live
        .filter(|row| args.matches(row.test))
        .collect::<Vec<_>>();
    let index = added_guard_witness::ts_added_guard_observer_index(
        module,
        line,
        header,
        owner,
        &live,
        alias_map,
        Some(root),
    )?;
    Some(assertions::key(live.get(index)?.test))
}

struct Arguments {
    count: usize,
    number: usize,
    string: Option<usize>,
}

// Only a bounded comparison on a parameter, optionally paired with a
// string operation on a different literal argument. In particular an
// unknown left operand of || could throw before reaching the comparison.
fn signature(owner: &TypeScriptOwner, source: &str, local: usize) -> Option<Arguments> {
    parse_on_worker(&owner.file, source, move |file, text, arena| {
        let expr = Parser::new(arena, text, source_type_for(file))
            .parse_expression()
            .ok()?;
        let (params, body) = match &expr {
            Expression::FunctionExpression(f) => (&f.params, f.body.as_ref()?),
            Expression::ArrowFunctionExpression(f) => (&f.params, &f.body),
            _ => return None,
        };
        let src = SourceText::new(text);
        let [
            before @ ..,
            Statement::IfStatement(branch),
            Statement::ReturnStatement(_),
        ] = body.statements.as_slice()
        else {
            return None;
        };
        if src.line_for_offset(branch.span.start as usize) != local + 1 {
            return None;
        }
        match &branch.consequent {
            Statement::ReturnStatement(_) => {}
            Statement::BlockStatement(block)
                if matches!(block.body.as_slice(), [Statement::ReturnStatement(_)]) => {}
            _ => return None,
        }
        let names = params
            .items
            .iter()
            .map(|param| {
                let BindingPattern::BindingIdentifier(id) = &param.pattern else {
                    return None;
                };
                param.initializer.is_none().then_some(id.name.as_str())
            })
            .collect::<Option<Vec<_>>>()?;
        let (comparison, string) = match branch.test.get_inner_expression() {
            Expression::LogicalExpression(pair) => {
                let (call, number) = match (
                    pair.left.get_inner_expression(),
                    pair.right.get_inner_expression(),
                ) {
                    (Expression::CallExpression(call), number)
                    | (number, Expression::CallExpression(call)) => (call, number),
                    _ => return None,
                };
                let Expression::StaticMemberExpression(member) = &call.callee else {
                    return None;
                };
                if !matches!(
                    member.property.name.as_str(),
                    "startsWith" | "endsWith" | "includes"
                ) || !matches!(
                    call.arguments.as_slice(),
                    [oxc_ast::ast::Argument::StringLiteral(_)]
                ) {
                    return None;
                }
                let index = names
                    .iter()
                    .position(|name| member.object.is_specific_id(name))?;
                (number, Some(index))
            }
            other => (other, None),
        };
        let number = names
            .iter()
            .position(|name| bound(comparison, name, text).is_some())?;
        // A preceding initializer, member access or arbitrary call can
        // throw before the guard. An earlier numeric exit is safe to
        // inspect here. The exit reader must also prove it is not taken.
        match before {
            [] => {}
            [Statement::IfStatement(early)]
                if early.alternate.is_none()
                    && matches!(&early.consequent, Statement::ReturnStatement(_))
                    && let Expression::BinaryExpression(test) =
                        early.test.get_inner_expression()
                    && (test.operator.is_compare() || test.operator.is_equality())
                    && ((test.left.is_specific_id(names[number])
                        && scalar(&test.right).is_some())
                        || (test.right.is_specific_id(names[number])
                            && scalar(&test.left).is_some())) => {}
            _ => return None,
        }
        Some(Arguments {
            count: names.len(),
            number,
            string,
        })
    })
    .ok()
    .flatten()
}

impl Arguments {
    fn matches(&self, test: &TypeScriptTest) -> bool {
        let Self {
            count,
            number,
            string,
        } = *self;
        let global_undefined = !test
            .scope_bindings
            .iter()
            .any(|name| name.name == "undefined")
            && !test
                .imports_in_file
                .iter()
                .any(|import| import.local == "undefined");
        parse_on_worker(&test.file, &test.body_text, move |file, text, arena| {
            let parsed = Parser::new(arena, text, source_type_for(file)).parse();
            if parsed.panicked || !parsed.errors.is_empty() {
                return None;
            }
            let [registration] = parsed.program.body.as_slice() else {
                return None;
            };
            let [statement] = helper_inline::test_callback_body(registration)? else {
                return None;
            };
            let (actual, expected) =
                getter_query_guard::assertion(statement, &["toBe", "toEqual", "toStrictEqual"])?;
            let Expression::CallExpression(call) = actual else {
                return None;
            };
            if call.optional || call.arguments.len() != count {
                return None;
            }
            let mut mixed = match expected {
                Expression::StringLiteral(_)
                | Expression::BooleanLiteral(_)
                | Expression::NullLiteral(_) => true,
                _ if global_undefined && expected.is_specific_id("undefined") => true,
                _ => {
                    scalar(expected)?;
                    false
                }
            };
            for (i, arg) in call.arguments.iter().enumerate() {
                let arg = arg.as_expression()?;
                if i != number && matches!(arg, Expression::StringLiteral(_)) {
                    mixed = true;
                } else if string == Some(i) || scalar(arg).is_none() {
                    return None;
                }
            }
            Some(mixed)
        })
        .ok()
        .flatten()
            == Some(true)
    }
}
