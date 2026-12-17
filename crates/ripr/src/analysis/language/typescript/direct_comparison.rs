//! #11034. Model a change to a returned comparison only when the same
//! assertion receives the whole result on both sides of the edit.
use super::bounded_read::read_small_source;
use super::*;

const MAX_RELATED_CANDIDATES: usize = 16;

pub(super) struct Witness {
    pub call: String,
    pub old: bool,
    pub new: bool,
    pub assertion: String,
    pub expected: bool,
}

/// The whole module must consist of the named export. Match the actual return
/// span as well as the new line, so a comment or another statement with the
/// same text cannot supply the site.
fn sole_return(root: &Path, owner: &TypeScriptOwner, line: usize, new: &str) -> Option<()> {
    let source = read_small_source(root, &owner.file)?;
    if source.lines().nth(line.checked_sub(1)?)?.trim() != new.trim() {
        return None;
    }
    let name = owner.name.clone();
    let parameter = owner.params.first()?.clone();
    super::parse::parse_on_worker(&owner.file, &source, move |_, source, allocator| {
        let lines = SourceText::new(source);
        let parsed = Parser::new(allocator, source, SourceType::ts()).parse();
        if !parsed.errors.is_empty() {
            return None;
        }
        let [Statement::ExportNamedDeclaration(export)] = parsed.program.body.as_slice() else {
            return None;
        };
        let Declaration::FunctionDeclaration(function) = export.declaration.as_ref()? else {
            return None;
        };
        let [param] = function.params.items.as_slice() else {
            return None;
        };
        let body = function.body.as_ref()?;
        let [Statement::ReturnStatement(ret)] = body.statements.as_slice() else {
            return None;
        };
        (function.id.as_ref()?.name == name.as_str()
            && !function.r#async
            && !function.generator
            && function.params.rest.is_none()
            && param.initializer.is_none()
            && super::owners::binding_identifier_name(&param.pattern) == Some(parameter.as_str())
            && body.directives.is_empty()
            && lines.line_for_offset(ret.span.start as usize) == line
            && lines.line_for_offset(ret.span.end as usize) == line)
            .then_some(())
    })
    .ok()?
}

/// Only unaliased value imports and a single direct registration. In particular
/// a setup call, mock factory, skipped registration or shadowing callback
/// parameter must not turn an extracted assertion into a live observation.
fn direct_argument(
    root: &Path,
    test: &TypeScriptTest,
    name: &str,
    owner_import: &str,
) -> Option<(i64, bool, usize)> {
    let [assertion] = test.assertions.as_slice() else {
        return None;
    };
    let offset = assertion.observed_start?;
    let line = assertion.line;
    let body = test.body_text.clone();
    if matches!(name, "it" | "test" | "expect") {
        return None;
    }
    let name = name.to_string();
    let owner_import = owner_import.to_string();
    let source = read_small_source(root, &test.file)?;
    super::parse::parse_on_worker(&test.file, &source, move |_, source, allocator| {
        let lines = SourceText::new(source);
        let parsed = Parser::new(allocator, source, SourceType::ts()).parse();
        if !parsed.errors.is_empty() {
            return None;
        }
        let [
            Statement::ImportDeclaration(a),
            Statement::ImportDeclaration(b),
            Statement::ExpressionStatement(registration),
        ] = parsed.program.body.as_slice()
        else {
            return None;
        };
        let Expression::CallExpression(register) = &registration.expression else {
            return None;
        };
        let Expression::Identifier(runner) = &register.callee else {
            return None;
        };
        let runner = runner.name.as_str();
        if register.optional
            || !matches!(runner, "test" | "it")
            || source.get(register.span.start as usize..register.span.end as usize)? != body
        {
            return None;
        }
        let mut imports = vec![];
        for import in [a, b] {
            if import.import_kind != ImportOrExportKind::Value || import.with_clause.is_some() {
                return None;
            }
            for specifier in import.specifiers.as_ref()? {
                let ImportDeclarationSpecifier::ImportSpecifier(spec) = specifier else {
                    return None;
                };
                if spec.import_kind != ImportOrExportKind::Value
                    || spec.imported.name() != spec.local.name
                {
                    return None;
                }
                imports.push((import.source.value.as_str(), spec.local.name.as_str()));
            }
        }
        if imports.len() != 3
            || ![
                ("vitest", runner),
                ("vitest", "expect"),
                (owner_import.as_str(), name.as_str()),
            ]
            .iter()
            .all(|pair| imports.contains(pair))
        {
            return None;
        }
        let [
            Argument::StringLiteral(_),
            Argument::ArrowFunctionExpression(callback),
        ] = register.arguments.as_slice()
        else {
            return None;
        };
        if callback.r#async
            || callback.expression
            || !callback.params.items.is_empty()
            || callback.params.rest.is_some()
        {
            return None;
        }
        let [Statement::ExpressionStatement(statement)] = callback.body.statements.as_slice()
        else {
            return None;
        };
        let Expression::CallExpression(matcher) = &statement.expression else {
            return None;
        };
        let Expression::StaticMemberExpression(member) = &matcher.callee else {
            return None;
        };
        let [Argument::BooleanLiteral(expected)] = matcher.arguments.as_slice() else {
            return None;
        };
        let Expression::CallExpression(expect) = &member.object else {
            return None;
        };
        let [Argument::CallExpression(call)] = expect.arguments.as_slice() else {
            return None;
        };
        let [arg] = call.arguments.as_slice() else {
            return None;
        };
        if matcher.optional
            || member.optional
            || expect.optional
            || call.optional
            || member.property.name != "toBe"
            || !matches!(&expect.callee, Expression::Identifier(id) if id.name == "expect")
            || !matches!(&call.callee, Expression::Identifier(id) if id.name == name.as_str())
            || call.span.start != offset
            || lines.line_for_offset(expect.span.start as usize) != line
        {
            return None;
        }
        let raw = source.get(arg.span().start as usize..arg.span().end as usize)?;
        let value = boundary_input::integer_literal(raw.strip_prefix('-').unwrap_or(raw))?;
        if !boundary_input::is_safe_number_integer(value) {
            return None;
        }
        Some((
            if raw.starts_with('-') { -value } else { value },
            expected.value,
            line,
        ))
    })
    .ok()?
}

/// Reach can match an extension-stripped module name. A positive result
/// needs the actual file. In particular Vitest can prefer owner.js to
/// owner.ts even for the same extensionless relative specifier.
fn exact_owner_file(root: &Path, test: &Path, source: &str, owner: &Path) -> bool {
    if !(source.starts_with("./") || source.starts_with("../"))
        || source.ends_with('/')
        || source.contains(['\\', '?', '#', '%'])
    {
        return false;
    }
    let Some(base) = relative_import_base(test, source) else {
        return false;
    };
    if base == owner {
        return true;
    }
    // #19511: the specifier names the owner without its source suffix, so a
    // dotted module (`../src/price.rules` for `price.rules.ts`) keeps its
    // last dot component; only the owner's own suffix is set aside.
    if base != owner.with_extension("") {
        return false;
    }
    // Treat a directory, symlink or unreadable sibling as ambiguous. Check
    // the same committed overlay that supplied the owner and test sources.
    let absent = |path: &Path| {
        use crate::analysis::committed_source::{CommittedSourceRead, lookup};
        match lookup(root, path) {
            CommittedSourceRead::AbsentAtHead => true,
            CommittedSourceRead::Committed(_) => false,
            CommittedSourceRead::Worktree => {
                let path = root.join(path);
                crate::analysis::input_boundary::observe_module_read(root, &path, false);
                std::fs::symlink_metadata(path)
                    .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
            }
        }
    };
    absent(&base)
        && super::related_tests::DIRECTORY_MODULE_EXTENSIONS
            .iter()
            .chain(["json"].iter())
            .all(|ext| {
                // Append to the whole stem: `with_extension` would turn
                // `price.rules` into `price.js` and probe the wrong file.
                let mut sibling = base.clone().into_os_string();
                sibling.push(".");
                sibling.push(ext);
                let sibling = PathBuf::from(sibling);
                sibling == owner || absent(&sibling)
            })
}

/// Where the sources are read from and what the root alias map models.
#[derive(Clone, Copy)]
pub(super) struct Workspace<'a> {
    pub root: Option<&'a Path>,
    pub alias_map: Option<&'a TsAliasMap>,
}

pub(super) fn witness(
    owner: &TypeScriptOwner,
    line: usize,
    new: &str,
    old: Option<&str>,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    activations: &[TypeScriptPredicateActivation],
    workspace: Workspace<'_>,
) -> Option<Witness> {
    let edit = ComparisonEdit::returned(old?, new)?;
    let root = workspace.root?;
    let alias_map = workspace.alias_map;
    if owner.params.as_slice() != [edit.parameter.as_str()]
        || candidates.len() > MAX_RELATED_CANDIDATES
    {
        return None;
    }
    sole_return(root, owner, line, new)?;
    candidates
        .iter()
        .zip(activations)
        .find_map(|(candidate, activation)| {
            let test = candidate.test;
            if *activation != TypeScriptPredicateActivation::Witnessed
                || !matches!(
                    candidate.relation,
                    TypeScriptRelationKind::DirectOwnerCall
                        | TypeScriptRelationKind::ImportedOwnerCall
                )
                || !test.mocks_in_file.is_empty()
            {
                return None;
            }
            let import = test
                .imports_in_file
                .iter()
                .find(|i| i.local == owner.name)?;
            if !exact_owner_file(root, &test.file, &import.source, &owner.file)
                || !import_source_matches_owner(import, &test.file, owner, None, Some(root))
            {
                return None;
            }
            let (input, expected, line) = direct_argument(root, test, &owner.name, &import.source)?;
            let (old, new) = edit.results(input as f64);
            // A bundler or runner alias can load another module for the
            // written specifier (`resolve.alias` in vitest.config.ts), so
            // the assertion may never receive the changed boolean. Checked
            // last: it reads the workspace's config files.
            if old == new || super::gap_reach::import_may_be_remapped(root, alias_map, &test.file) {
                return None;
            }
            Some(Witness {
                call: format!("{}({input})", owner.name),
                assertion: format!(
                    "{}:{line}",
                    test.file.display().to_string().replace('\\', "/")
                ),
                old,
                new,
                expected,
            })
        })
}
