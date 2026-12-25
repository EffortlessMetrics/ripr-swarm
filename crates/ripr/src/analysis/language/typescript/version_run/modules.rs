//! The other files of the project a version reads through relative imports.

use super::*;
use oxc_allocator::Allocator;

/// Modules read for one owner; an import beyond them stays unread.
const MAX_MODULES: usize = 16;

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
) -> Option<Vec<facts::FileFacts>> {
    let mut placed: Vec<Placed<'a>> = vec![(path.to_path_buf(), frame, program)];
    let mut read = Vec::new();
    let mut at = 0;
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
                let frame = run.frame(None, true, steady_names(&program.body, &facts));
                read.push(facts);
                placed.push((file, frame, program));
                Some(frame)
            };
            match statement {
                Statement::ImportDeclaration(import) if !import.import_kind.is_type() => {
                    for specifier in import.specifiers.iter().flatten() {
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
    Some(read)
}

fn text_of<'a>(name: &str, allocator: &'a Allocator) -> &'a str {
    allocator.alloc_str(name)
}
