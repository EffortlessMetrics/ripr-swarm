//! Narrow alternate spellings that can retain an existing return
//! observation. They do not qualify for a new predicate credit or repair.

use super::*;
use oxc_ast::ast::{ClassElement, MethodDefinitionKind, ObjectPropertyKind, PropertyKey};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Target {
    Named,
    Instance(String),
    Property(String),
}

pub(super) struct Binding {
    name: String,
    pub(super) target: Target,
    pub(super) line: usize,
    pub(super) text: String,
}

impl Binding {
    pub(super) fn same(&self, old: &Self) -> bool {
        self.name == old.name && self.target == old.target
    }

    pub(super) fn matches(&self, owner: &TypeScriptOwner) -> bool {
        self.name == owner.name
            && (owner.start_line..=owner.end_line).contains(&self.line)
            && match &self.target {
                Target::Named => owner.source_text.as_deref() == Some(&self.text),
                Target::Instance(class) => owner.class_name.as_ref() == Some(class),
                Target::Property(_) => owner.source_text.is_none(),
            }
    }
}

/// A single exported declaration, no rebind, computed lookup, constructor,
/// sibling method, or other executable statement. For a method the parser
/// already verified the key, so parse the same body as a function below.
pub(super) fn single(program: &oxc_ast::ast::Program<'_>, source: &str) -> Option<Binding> {
    let lines = SourceText::new(source);
    let binding = |name: &str, target, span: oxc_span::Span| {
        let raw = span.source_text(source);
        Some(Binding {
            name: name.to_owned(),
            line: lines.line_for_offset(span.start as usize),
            text: if target == Target::Named {
                raw.to_owned()
            } else {
                format!("function {raw}")
            },
            target,
        })
    };
    let [Statement::ExportNamedDeclaration(export)] = program.body.as_slice() else {
        let [
            Statement::FunctionDeclaration(f),
            Statement::ExportNamedDeclaration(export),
        ] = program.body.as_slice()
        else {
            return None;
        };
        let [spec] = export.specifiers.as_slice() else {
            return None;
        };
        let name = f.id.as_ref()?.name.as_str();
        if export.source.is_some()
            || spec.local.name() != name
            || spec.exported.name() != name
            || export.export_kind.is_type()
            || spec.export_kind.is_type()
        {
            return None;
        }
        return binding(name, Target::Named, f.span);
    };
    match export.declaration.as_ref()? {
        Declaration::ClassDeclaration(class)
            if class.super_class.is_none() && class.decorators.is_empty() =>
        {
            let [ClassElement::MethodDefinition(method)] = class.body.body.as_slice() else {
                return None;
            };
            let PropertyKey::StaticIdentifier(id) = &method.key else {
                return None;
            };
            if method.kind != MethodDefinitionKind::Method
                || method.computed
                || method.r#static
                || method.value.r#async
                || method.value.generator
                || !method.decorators.is_empty()
            {
                return None;
            }
            binding(
                id.name.as_str(),
                Target::Instance(class.id.as_ref()?.name.to_string()),
                method.span,
            )
        }
        Declaration::VariableDeclaration(vars)
            if vars.kind == oxc_ast::ast::VariableDeclarationKind::Const =>
        {
            let [declarator] = vars.declarations.as_slice() else {
                return None;
            };
            let BindingPattern::BindingIdentifier(id) = &declarator.id else {
                return None;
            };
            let Expression::ObjectExpression(object) = declarator.init.as_ref()? else {
                return None;
            };
            let [ObjectPropertyKind::ObjectProperty(property)] = object.properties.as_slice()
            else {
                return None;
            };
            let PropertyKey::StaticIdentifier(key) = &property.key else {
                return None;
            };
            let Expression::FunctionExpression(method) = &property.value else {
                return None;
            };
            if !property.method || property.computed || method.r#async || method.generator {
                return None;
            }
            binding(
                id.name.as_str(),
                Target::Property(key.name.to_string()),
                property.span,
            )
        }
        _ => None,
    }
}

/// A different import path alone cannot exclude re-exports, aliases or
/// wrappers. Bound this exception to a simple returning declaration from
/// an unambiguous source already held by the analysis.
pub(super) fn constant_import(
    import: &TypeScriptImport,
    test_file: &Path,
    sources: &std::collections::HashMap<String, &String>,
    alias_map: Option<&TsAliasMap>,
    root: &Path,
    cache: &mut BTreeMap<String, BTreeSet<String>>,
) -> bool {
    let (Some(name), Some(module)) = (
        import.imported.as_ref(),
        related_tests::normalized_relative_import_module(
            test_file,
            &import.source,
            alias_map,
            Some(root),
        ),
    ) else {
        return false;
    };
    let exports = cache.entry(module.clone()).or_insert_with(|| {
        let mut candidates = setup_file_mocks::module_file_candidates(&module)
            .into_iter()
            .filter_map(|path| sources.get(&path).map(|source| (path, *source)));
        let Some((path, source)) = candidates.next() else {
            return BTreeSet::new();
        };
        if candidates.next().is_some() {
            return BTreeSet::new();
        }
        parse_on_worker(Path::new(&path), source, |file, text, arena| {
            let tree = Parser::new(arena, text, source_type_for(file)).parse();
            if tree.panicked || !tree.errors.is_empty() {
                return BTreeSet::new();
            }
            let mut load = module_siblings::LoadOrder::new(&tree.program);
            let mut names = BTreeSet::new();
            for statement in &tree.program.body {
                if !load.admit(statement, text, &[]) {
                    return BTreeSet::new();
                }
                if let Statement::ExportNamedDeclaration(export) = statement
                    && let Some(Declaration::FunctionDeclaration(f)) = &export.declaration
                    && let Some(id) = &f.id
                    && !f.generator
                    && !f.r#async
                    && f.params.rest.is_none()
                    && f.params.items.iter().all(|p| {
                        p.initializer.is_none()
                            && matches!(p.pattern, BindingPattern::BindingIdentifier(_))
                    })
                    && let Some(body) = &f.body
                    && let [Statement::ReturnStatement(ret)] = body.statements.as_slice()
                    && ret.argument.as_ref().and_then(scalar).is_some()
                {
                    names.insert(id.name.to_string());
                }
            }
            names
        })
        .unwrap_or_default()
    });
    exports.contains(name)
}
