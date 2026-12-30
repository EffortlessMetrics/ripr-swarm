//! #21728: a synchronous method on a fresh argument can pass the result
//! back to a local. Pair the two calls and the capture before lending any
//! boundary credit. Never treat the local as the function's return value.

use super::*;
use oxc_ast::ast::CallExpression;

pub(super) type Sources = std::collections::HashMap<PathBuf, String>;

fn javascript<'a>(sources: &'a Sources, file: &Path) -> Option<&'a str> {
    let text = sources.get(file)?;
    if !matches!(file.extension()?.to_str()?, "js" | "cjs")
        || text.len() as u64 > bounded_read::MAX_WITNESS_SOURCE_BYTES
        // Source reads strip a UTF-8 BOM, so a hashbang here might not
        // have been at byte zero. Node rejects that file before registration.
        || text.trim_start_matches('\u{feff}').starts_with("#!")
        // Parsing can succeed for a numeric string escape that prevents
        // the whole strict-mode script from loading (even in a test title).
        || text.as_bytes().windows(2).any(|pair| matches!(pair, [b'\\', b'0'..=b'9']))
    {
        return None;
    }
    Some(text)
}

/// Node reads both fields during loading. Require strings when present
/// and reject ambiguous duplicates instead of taking the last JSON value.
#[derive(serde::Deserialize)]
struct NodePackage {
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default, rename = "name")]
    _name: String,
}

#[derive(serde::Deserialize)]
struct TestPackage {
    #[serde(flatten)]
    module: NodePackage,
    #[serde(default)]
    scripts: Scripts,
}

#[derive(Default, serde::Deserialize)]
struct Scripts {
    test: Option<String>,
}

// #17986 withdraws credit only on clear exclusion. For new callback
// credit, a declared script must actually select this file. A preload
// can replace strictEqual, and a directory can run only its index.js.
fn selects(script: &str, relative: &str) -> bool {
    if !node_test_selection::runnable_path(relative) {
        return false;
    }
    let mut words = script
        .split([' ', '\t'])
        .filter(|word| !word.is_empty())
        .peekable();
    if words.next() != Some("node") || words.next() != Some("--test") {
        return false;
    }
    if words.peek().is_none() {
        // Node skips hidden files and directories during default discovery.
        // A literal argument can still name such a file.
        return !relative.split('/').any(|part| part.starts_with('.'))
            && node_test_selection::default_selects(relative);
    }
    let mut selected = false;
    for path in words {
        if path.starts_with(['-', '/'])
            || path.split('/').any(|part| part == "..")
            || !path
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"./_-".contains(&b))
        {
            return false;
        }
        selected |= path.strip_prefix("./").unwrap_or(path) == relative;
    }
    selected
}

enum FileRole {
    Owner,
    Test,
}

/// A `.cjs` file declares its own format. A `.js` file can inherit its
/// format from outside the snapshot. For a missing or incompatible
/// format, keep the assertion as a verification target without credit.
fn commonjs_selection(root: &Path, file: &Path, role: FileRole) -> Option<bool> {
    let mut format_known = file.extension()? == "cjs";
    let mut selected = None;
    for dir in file.parent()?.ancestors() {
        let manifest = dir.join("package.json");
        // Ascend only if the file is absent. A closer symlink, unsupported
        // object or failed metadata read cannot establish the package type.
        if related_tests::import_file_present(root, &manifest)? {
            let text = bounded_read::read_small_source(root, &manifest)?;
            // A .cjs entry point still needs a readable package object.
            if !text.trim_start().starts_with('{') {
                return None;
            }
            // A shared ancestor can select a nested test. A sibling
            // source package only participates in loading its module.
            let module: NodePackage = match role {
                FileRole::Owner => serde_json::from_str(&text).ok()?,
                FileRole::Test => {
                    let package: TestPackage = serde_json::from_str(&text).ok()?;
                    if let Some(script) = package.scripts.test {
                        let relative = file.strip_prefix(dir).ok()?;
                        let matches = selects(&script, &normalized_path(relative));
                        selected = Some(selected.unwrap_or(true) && matches);
                    }
                    package.module
                }
            };
            // Only the nearest manifest sets the format of a .js file.
            if !format_known {
                match module.kind.as_str() {
                    "" | "commonjs" => format_known = true,
                    // Node fails at require or module.exports before the
                    // assertion runs. Adding the same check cannot help.
                    "module" => return Some(false),
                    _ => return None,
                }
            }
        }
    }
    Some(
        format_known
            && match role {
                FileRole::Owner => true,
                FileRole::Test => {
                    selected.unwrap_or_else(|| selects("node --test", &normalized_path(file)))
                }
            },
    )
}

// The syntax parser alone accepts strict-mode reserved bindings.
fn valid_binding(name: &str) -> bool {
    !matches!(name, "arguments" | "eval") && !oxc_syntax::keyword::is_reserved_keyword(name)
}

/// The literal input at which the old guard forwarded the input itself,
/// and the method that now receives a different literal on that same input.
pub(super) struct Capture {
    method: String,
    low: i64,
    input: i64,
    fallback: i64,
    no_shadow: std::cell::OnceCell<bool>,
}

pub(super) fn changed_capture(
    owner: &TypeScriptOwner,
    line: usize,
    previous: &str,
    sources: &Sources,
) -> Option<Capture> {
    // Avoid CommonJS wrapper parameters and bindings the test also imports.
    if !valid_binding(&owner.name)
        || matches!(
            owner.name.as_str(),
            "module" | "exports" | "require" | "__filename" | "__dirname" | "assert" | "test"
        )
    {
        return None;
    }
    let source = javascript(sources, &owner.file)?;
    let name = owner.name.clone();
    let previous = previous.trim().to_owned();
    parse_on_worker(&owner.file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        let [Statement::FunctionDeclaration(function), export] = parsed.program.body.as_slice()
        else {
            return None;
        };
        // The whole module declares and exports this function. No other
        // statement can replace the export or the callback's receiver.
        let (
            AssignmentTarget::StaticMemberExpression(target),
            Expression::ObjectExpression(exports),
        ) = assignment(export)?
        else {
            return None;
        };
        let [Property::ObjectProperty(slot)] = exports.properties.as_slice() else {
            return None;
        };
        if !parsed.errors.is_empty()
            || function.id.as_ref()?.name != name.as_str()
            || identifier(&target.object)? != "module"
            || target.property.name != "exports"
            || !slot.shorthand
            || identifier(&slot.value)? != name
        {
            return None;
        }
        let (receiver, scalar) = parameters(function)?;
        let [Statement::IfStatement(branch)] = function.body.as_ref()?.statements.as_slice() else {
            return None;
        };
        let Expression::LogicalExpression(range) = &branch.test else {
            return None;
        };
        let (Expression::BinaryExpression(lower), Expression::BinaryExpression(upper)) =
            (&range.left, &range.right)
        else {
            return None;
        };
        let low = integer(&lower.right)?;
        let input = integer(&upper.right)?;
        if receiver == scalar
            || !valid_binding(receiver)
            || !valid_binding(scalar)
            || range.operator != LogicalOperator::And
            || lower.operator != BinaryOperator::GreaterEqualThan
            || upper.operator != BinaryOperator::LessThan
            || identifier(&lower.left)? != scalar
            || identifier(&upper.left)? != scalar
            || low > input
        {
            return None;
        }
        // Reconstruct the old line at the actual upper comparison token.
        // A <= changed inside a comment is not this edit.
        let end = upper.left.span().end as usize;
        let between = source.get(end..upper.right.span().start as usize)?;
        let at = end + between.find('<')?;
        let prefix = source.get(..at)?;
        if between.trim() != "<" || prefix.lines().count() != line {
            return None;
        }
        let before = prefix.rsplit('\n').next()?.trim_start();
        let after = source.get(at + 1..)?.lines().next()?.trim_end();
        if previous.strip_prefix(before)?.strip_prefix("<=")? != after {
            return None;
        }
        let (method, forwarded) = sent_value(&branch.consequent, receiver)?;
        let (other, fallback) = sent_value(branch.alternate.as_ref()?, receiver)?;
        let fallback = integer(fallback)?;
        (method == other && identifier(forwarded)? == scalar && fallback != input).then(|| {
            Capture {
                method: method.to_owned(),
                low,
                input,
                fallback,
                no_shadow: std::cell::OnceCell::new(),
            }
        })
    })
    .ok()?
}

fn invocation<'a>(statement: &'a Statement<'a>) -> Option<&'a CallExpression<'a>> {
    let Statement::ExpressionStatement(statement) = statement else {
        return None;
    };
    let Expression::CallExpression(call) = &statement.expression else {
        return None;
    };
    (!call.optional).then_some(call)
}

fn sent_value<'a>(arm: &'a Statement<'a>, receiver: &str) -> Option<(&'a str, &'a Expression<'a>)> {
    let arm = if let Statement::BlockStatement(block) = arm {
        let [statement] = block.body.as_slice() else {
            return None;
        };
        statement
    } else {
        arm
    };
    let call = invocation(arm)?;
    let [value] = call.arguments.as_slice() else {
        return None;
    };
    Some((member(&call.callee, receiver)?, value.as_expression()?))
}

// The shared source overlay need not load or track an extensionless
// file. When it is missing on disk a committed copy could still take
// precedence. Ask about that one name, once per qualifying owner, without
// adding work to unrelated analyses or relying on a staged deletion.
fn absent_at_head(root: &Path, base: &Path) -> Option<bool> {
    if crate::git::inherited_repository_selector().is_some() {
        return None;
    }
    let mut checkout = false;
    // An explicit --root . can be inside a larger checkout.
    let absolute = root.canonicalize().ok()?;
    for dir in absolute.ancestors() {
        let marker = dir.join(".git");
        match marker.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return None,
            // An empty .git directory cannot contain a checkout. Keep
            // walking for an outer one. A linked worktree has a gitfile.
            Ok(meta) if meta.is_dir() && marker.read_dir().ok()?.next().is_none() => continue,
            Ok(_) => {
                checkout = true;
                break;
            }
        }
    }
    if !checkout {
        // Explicit diffs outside a checkout see just the files on disk.
        return Some(true);
    }
    let output = crate::git::run_git_output_with_deadline_and_limit(
        root,
        &[
            "--literal-pathspecs",
            "ls-tree",
            "-z",
            "HEAD",
            "--",
            base.to_str()?,
        ],
        std::time::Duration::from_secs(2),
        4096,
    )
    .ok()?;
    Some(output.status.success() && output.stdout.is_empty())
}

pub(super) enum Observation {
    Selected,
    RunnerUnconfirmed,
}

impl Capture {
    pub(super) fn observed_by(
        &self,
        test: &TypeScriptTest,
        assertion: &TypeScriptAssertion,
        owner: &TypeScriptOwner,
        sources: &Sources,
        root: &Path,
    ) -> Option<Observation> {
        let source = javascript(sources, &test.file)?;
        let import = test.imports_in_file.iter().find(|i| {
            i.local == owner.name && i.imported.as_deref() == Some(owner.name.as_str())
        })?;
        // A final dot segment requests a directory, even if normalizing
        // the specifier would produce the owner's file name.
        if test.require_rebound_in_file
            || matches!(import.source.rsplit('/').next()?, "." | "..")
            || !direct_comparison::exact_owner_file(root, &test.file, &import.source, &owner.file)
        {
            return None;
        }
        let base = relative_import_base(&test.file, &import.source)?;
        if base != owner.file
            && (owner.file.extension()? != "js" || related_tests::import_file_present(root, &base)?)
        {
            return None;
        }
        let offset = assertion.observed_start?;
        let name = owner.name.clone();
        let specifier = import.source.clone();
        let body = test.body_text.clone();
        let method = self.method.clone();
        let (low, high, fallback) = (self.low, self.input, self.fallback);
        let matches = parse_on_worker(&test.file, source, move |file, source, allocator| {
            let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
            let [a, b, c, registrations @ ..] = parsed.program.body.as_slice() else {
                return None;
            };
            let imports = [required(a)?, required(b)?, required(c)?];
            if !parsed.errors.is_empty()
                || registrations.len() > MAX_CALLBACK_CANDIDATES
                || !imports.contains(&("node:test", "test", true))
                || !imports.contains(&("node:assert", "assert", false))
                || !imports.contains(&(specifier.as_str(), name.as_str(), true))
            {
                return None;
            }
            // Every other registration must also be understood. In
            // particular a sibling cannot replace assert or stop the process.
            let mut matched = false;
            for registration in registrations {
                let Statement::ExpressionStatement(stmt) = registration else {
                    return None;
                };
                let run = invocation(registration)?;
                if identifier(&run.callee)? != "test" {
                    return None;
                }
                let statements = registration_body(&stmt.expression)?;
                match statements {
                    [] => continue,
                    [one] => {
                        let (left, right) = strict_equal(one)?;
                        if integer(left)? != integer(right)? {
                            return None;
                        }
                    }
                    [decl, invoke, check] => {
                        let (argument, expected, at) =
                            checked_call(decl, invoke, check, &name, &method)?;
                        let old = if (low..=high).contains(&argument) {
                            argument
                        } else {
                            fallback
                        };
                        if old != expected {
                            return None;
                        }
                        if at == offset {
                            matched = argument == high
                                && source.get(run.span.start as usize..run.span.end as usize)?
                                    == body;
                        }
                    }
                    _ => return None,
                }
            }
            Some(matched)
        })
        .ok()??;
        if !matches {
            return None;
        }
        if base != owner.file
            && !*self
                .no_shadow
                .get_or_init(|| absent_at_head(root, &base) == Some(true))
        {
            return None;
        }
        // The capture matched. An unreadable manifest leaves execution
        // uncertain, but the test already contains the assertion.
        let selected = commonjs_selection(root, &owner.file, FileRole::Owner) == Some(true)
            && commonjs_selection(root, &test.file, FileRole::Test) == Some(true);
        Some(if selected {
            Observation::Selected
        } else {
            Observation::RunnerUnconfirmed
        })
    }
}

fn strict_equal<'a>(stmt: &'a Statement<'a>) -> Option<(&'a Expression<'a>, &'a Expression<'a>)> {
    let call = invocation(stmt)?;
    let [left, right] = call.arguments.as_slice() else {
        return None;
    };
    (member(&call.callee, "assert")? == "strictEqual")
        .then_some((left.as_expression()?, right.as_expression()?))
}

fn checked_call<'a>(
    decl: &'a Statement<'a>,
    invoke: &'a Statement<'a>,
    check: &'a Statement<'a>,
    name: &str,
    method: &str,
) -> Option<(i64, i64, u32)> {
    let Statement::VariableDeclaration(decl) = decl else {
        return None;
    };
    let [local] = decl.declarations.as_slice() else {
        return None;
    };
    let BindingPattern::BindingIdentifier(binding) = &local.id else {
        return None;
    };
    let captured = binding.name.as_str();
    let Statement::ExpressionStatement(invoke) = invoke else {
        return None;
    };
    let [Argument::ObjectExpression(object), value] = call(&invoke.expression, name)? else {
        return None;
    };
    let [Property::ObjectProperty(property)] = object.properties.as_slice() else {
        return None;
    };
    let (actual, expected) = strict_equal(check)?;
    (decl.kind == VariableDeclarationKind::Let
        && local.init.is_none()
        && valid_binding(captured)
        && captured != "assert"
        && captured != name
        && copies_argument(property, method, captured)?
        && identifier(actual)? == captured)
        .then_some((
            integer(value.as_expression()?)?,
            integer(expected)?,
            actual.span().start,
        ))
}

/// Only a simple top-level require can precede the registration. In
/// particular, no setup statement can replace the assertion or owner.
fn required<'a>(statement: &'a Statement<'a>) -> Option<(&'a str, &'a str, bool)> {
    let Statement::VariableDeclaration(decl) = statement else {
        return None;
    };
    let [local] = decl.declarations.as_slice() else {
        return None;
    };
    let [Argument::StringLiteral(module)] = call(local.init.as_ref()?, "require")? else {
        return None;
    };
    let (id, destructured) = match &local.id {
        BindingPattern::BindingIdentifier(id) => (id, false),
        BindingPattern::ObjectPattern(pattern) if pattern.rest.is_none() => {
            let [prop] = pattern.properties.as_slice() else {
                return None;
            };
            let BindingPattern::BindingIdentifier(id) = &prop.value else {
                return None;
            };
            if !prop.shorthand || prop.computed {
                return None;
            }
            (id, true)
        }
        _ => return None,
    };
    (decl.kind == VariableDeclarationKind::Const).then_some((
        module.value.as_str(),
        id.name.as_str(),
        destructured,
    ))
}

fn copies_argument(
    property: &oxc_ast::ast::ObjectProperty<'_>,
    method: &str,
    local: &str,
) -> Option<bool> {
    let PropertyKey::StaticIdentifier(key) = &property.key else {
        return None;
    };
    let Expression::FunctionExpression(callback) = &property.value else {
        return None;
    };
    let [param] = callback.params.items.as_slice() else {
        return None;
    };
    let BindingPattern::BindingIdentifier(param_name) = &param.pattern else {
        return None;
    };
    let [write] = callback.body.as_ref()?.statements.as_slice() else {
        return None;
    };
    let (AssignmentTarget::AssignmentTargetIdentifier(target), value) = assignment(write)? else {
        return None;
    };
    Some(
        key.name == method
            && property.method
            && !property.computed
            && property.kind == PropertyKind::Init
            && !callback.r#async
            && !callback.generator
            && callback.params.rest.is_none()
            && param.initializer.is_none()
            && valid_binding(&param_name.name)
            && param_name.name != local
            && target.name == local
            && identifier(value)? == param_name.name.as_str(),
    )
}
