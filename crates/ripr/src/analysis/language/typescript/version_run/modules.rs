//! The other files of the project a version reads through relative imports.

use super::*;
use oxc_allocator::Allocator;

/// Modules read for one owner; an import beyond them stays unread.
const MAX_MODULES: usize = 48;

/// A module and its frame.
type Placed<'a> = (PathBuf, usize, &'a Program<'a>);

/// Gives every relative named import of the owner's file, and of the files it
/// leads to, the module it names. A package, a namespace import, a file that
/// does not parse and a module that cannot be found stay unread.
pub(super) fn link<'a>(
    run: &mut Run<'a>,
    frame: usize,
    path: &Path,
    program: &'a Program<'a>,
    load: &Load,
    allocator: &'a Allocator,
) -> Option<Vec<(usize, facts::FileFacts)>> {
    let mut placed: Vec<Placed<'a>> = vec![(path.to_path_buf(), frame, program)];
    let mut read = Vec::new();
    link_from(run, &mut placed, 0, &mut read, load, allocator)?;
    Some(read)
}

/// Links what a test file imports beside the owner: a helper of the project
/// that reads the owner reads the version under test.
pub(super) fn link_test<'a>(
    version: &mut Version<'a>,
    path: &Path,
    program: &'a Program<'a>,
    load: &Load,
    allocator: &'a Allocator,
) -> Option<()> {
    let run = &mut version.run;
    let frame = run.frame(None, true, Vec::new());
    let mut placed: Vec<Placed<'a>> = vec![
        (version.path.clone(), version.module, version.program),
        (path.to_path_buf(), frame, program),
    ];
    link_from(run, &mut placed, 1, &mut version.imported, load, allocator)?;
    version.test_imports = run.names_of(frame);
    Some(())
}

/// Follows the imports of the modules placed at `at` and later.
fn link_from<'a>(
    run: &mut Run<'a>,
    placed: &mut Vec<Placed<'a>>,
    mut at: usize,
    read: &mut Vec<(usize, facts::FileFacts)>,
    load: &Load,
    allocator: &'a Allocator,
) -> Option<()> {
    while let Some((importer, frame, program)) = placed.get(at).cloned() {
        at += 1;
        let mut names = Vec::new();
        let mut exports = Vec::new();
        for statement in &program.body {
            let mut module = |source: &str| {
                let (file, text) = load(&importer, source)?;
                if let Some((_, frame, _)) = placed.iter().find(|(known, ..)| *known == file) {
                    return Some(*frame);
                }
                if placed.len() > MAX_MODULES || text.len() > MAX_SOURCE {
                    return None;
                }
                let program = parsed(&file, &text, allocator)?;
                let facts = facts::FileFacts::read(program, &[]);
                if !facts.keeps_builtins() {
                    return None;
                }
                let mut names = steady_names(&program.body, &facts);
                names.splice(0..0, facts.own_builtins());
                let frame = run.frame(None, true, names);
                read.push((frame, facts));
                placed.push((file, frame, program));
                Some(frame)
            };
            match statement {
                Statement::ImportDeclaration(import) if !import.import_kind.is_type() => {
                    for specifier in import.specifiers.iter().flatten() {
                        if let ImportDeclarationSpecifier::ImportNamespaceSpecifier(whole) =
                            specifier
                        {
                            let local = whole.local.name.as_str();
                            // Handed on (`patch(sizes)`), it may be changed.
                            if facts::FileFacts::read(program, &[]).only_reads(local)
                                && let Some(module) = module(import.source.value.as_str())
                            {
                                names.push((local, Binding::Module(module)));
                            }
                            continue;
                        }
                        let imported = match specifier {
                            ImportDeclarationSpecifier::ImportSpecifier(named) => {
                                named.imported.name().as_str()
                            }
                            ImportDeclarationSpecifier::ImportDefaultSpecifier(_) => "default",
                            ImportDeclarationSpecifier::ImportNamespaceSpecifier(_) => continue,
                        };
                        if let Some(module) = module(import.source.value.as_str()) {
                            let local = specifier.local().name.as_str();
                            names.push((
                                local,
                                Binding::Import(module, text_of(imported, allocator)),
                            ));
                        }
                    }
                }
                Statement::ExportNamedDeclaration(export) => {
                    let from = export
                        .source
                        .as_ref()
                        .map(|source| module(source.value.as_str()));
                    for specifier in &export.specifiers {
                        let exported = text_of(specifier.exported.name().as_str(), allocator);
                        let local = text_of(specifier.local.name().as_str(), allocator);
                        match from {
                            Some(Some(module)) => {
                                exports.push(Export::From(exported, module, local));
                            }
                            Some(None) => {}
                            None => exports.push(Export::Own(exported, local)),
                        }
                    }
                    if let Some(declaration) = &export.declaration {
                        let mut declared = Vec::new();
                        interpreter::declaration_names(declaration, &mut declared);
                        exports.extend(
                            declared
                                .into_iter()
                                .map(|(name, _)| Export::Own(name, name)),
                        );
                    }
                }
                Statement::ExportDefaultDeclaration(export) => match &export.declaration {
                    ExportDefaultDeclarationKind::Identifier(name) => {
                        exports.push(Export::Own("default", name.name.as_str()));
                    }
                    ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
                        if let Some(name) = &function.id {
                            exports.push(Export::Own("default", name.name.as_str()));
                        }
                    }
                    ExportDefaultDeclarationKind::ClassDeclaration(class) => {
                        if let Some(name) = &class.id {
                            exports.push(Export::Own("default", name.name.as_str()));
                        }
                    }
                    _ => {}
                },
                Statement::ExportAllDeclaration(all) if all.exported.is_none() => {
                    if let Some(module) = module(all.source.value.as_str()) {
                        exports.push(Export::Star(module));
                    }
                }
                _ => {}
            }
        }
        run.link_module(frame, names, exports)?;
    }
    Some(())
}

fn text_of<'a>(name: &str, allocator: &'a Allocator) -> &'a str {
    allocator.alloc_str(name)
}
