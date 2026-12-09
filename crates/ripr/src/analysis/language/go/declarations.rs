//! File-local standard testing declarations. These facts say nothing about
//! test selection, execution, or oracle strength.
use std::{collections::BTreeMap, ops::Range};

use tree_sitter::Node;
use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};

mod example_output;
pub(super) mod subtests;
pub(super) use example_output::ExampleOutput;

use super::{
    imports::{FileImports, Target},
    parser::Limit,
    role::GoFileRole,
    scope::{Enclosing, Owner, ScopeFacts},
};
use crate::analysis::go_package::{Ownership, PackageFacts, PackageId};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Test,
    Benchmark,
    Fuzz,
    TestMain,
    Example(ExampleOutput),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Declaration {
    pub(super) kind: Kind,
    pub(super) name: String,
    pub(super) declaration: Range<usize>,
    pub(super) body: Range<usize>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Declarations {
    pub(super) schema_version: u32,
    pub(super) project_revision: String,
    pub(super) source_digest: String,
    pub(super) file: String,
    pub(super) module: String,
    pub(super) directory: Option<String>,
    pub(super) package: String,
    pub(super) role: GoFileRole,
    pub(super) rows: Vec<Declaration>,
    // Keyed by the owning test declaration start in this captured file.
    pub(super) subtests: BTreeMap<usize, subtests::Tree>,
    pub(super) damaged: Vec<Range<usize>>,
    pub(super) unresolved_bindings: Vec<Range<usize>>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum FileResult {
    Discovered(Box<Declarations>),
    MissingPackage,
    StaleInputs,
    Excluded(GoFileRole),
}

pub(super) struct FileSyntax<'a, 'tree> {
    pub(super) path: &'a str,
    pub(super) source: &'a str,
    pub(super) root: Node<'tree>,
    pub(super) role: GoFileRole,
}

pub(super) fn discover(
    syntax: FileSyntax<'_, '_>,
    packages: &PackageFacts<'_>,
    imports: &FileImports<'_, PackageId<'_>>,
    cancelled: impl Fn() -> bool,
) -> Result<FileResult, Limit> {
    let FileSyntax {
        path: file,
        source,
        root,
        role,
    } = syntax;
    let Some(package_file) = packages.sources.get(file) else {
        return Ok(FileResult::MissingPackage);
    };
    let Ownership::Module(package) = &package_file.ownership else {
        return Ok(FileResult::MissingPackage);
    };
    let current = imports.identity.project.as_ref().is_some_and(|p| {
        p.file == file
            && p.revision == packages.currentness
            && p.package == package
            && p.captured_source == source
    }) && package_file
        .name_span
        .as_ref()
        .and_then(|r| source.get(r.clone()))
        == Some(package.name);
    if !current {
        return Ok(FileResult::StaleInputs);
    }

    if !matches!(role, GoFileRole::SamePackageTest | GoFileRole::ExternalTest) {
        return Ok(FileResult::Excluded(role));
    }
    let scopes = ScopeFacts::collect_from_tree(source, root, &cancelled)?;
    let lookup = scopes.import_lookup(file, &packages.currentness, imports);
    let testing_import = |alias: Node<'_>| match scopes.owner_at(alias.byte_range(), &lookup) {
        Owner::Enclosing(Enclosing::Import {
            path: "testing", ..
        }) if imports
            .registered(&source[alias.byte_range()])
            .is_some_and(|r| matches!(r.target, Target::External)) =>
        {
            Some(true)
        }
        Owner::Limited(_) | Owner::NotAUse => None,
        _ => Some(false),
    };
    let mut result = Declarations {
        schema_version: 2,
        project_revision: packages.currentness.clone(),
        source_digest: imports.identity.source_digest.clone(),
        file: file.to_owned(),
        module: package.module.to_owned(),
        directory: package.directory.map(str::to_owned),
        package: package.name.to_owned(),
        role,
        rows: Vec::new(),
        subtests: BTreeMap::new(),
        damaged: Vec::new(),
        unresolved_bindings: Vec::new(),
    };
    for node in root.named_children(&mut root.walk()) {
        if cancelled() {
            return Err(Limit::Cancelled);
        }
        if node.has_error() {
            if let Some(callbacks) = scopes.damaged_callbacks.get(&node.start_byte()) {
                result.damaged.extend(callbacks.iter().cloned());
            } else {
                result.damaged.push(node.byte_range());
                continue;
            }
        }
        if node.kind() != "function_declaration"
            || node.child_by_field_name("type_parameters").is_some()
        {
            continue;
        }
        let (Some(name), Some(body), Some(parameters)) = (
            node.child_by_field_name("name"),
            node.child_by_field_name("body"),
            node.child_by_field_name("parameters"),
        ) else {
            continue;
        };
        let name = &source[name.byte_range()];
        if node.child_by_field_name("result").is_some_and(|r| {
            r.kind() != "parameter_list" || meaningful_children(r).next().is_some()
        }) {
            continue;
        }
        if admitted_name(name, "Example") {
            if meaningful_children(parameters).next().is_none() {
                result.rows.push(Declaration {
                    kind: Kind::Example(example_output::read(body, source, &cancelled)?),
                    name: name.to_owned(),
                    declaration: node.byte_range(),
                    body: body.byte_range(),
                });
            }
            continue;
        }
        let Some(prefix) = ["Test", "Benchmark", "Fuzz"]
            .into_iter()
            .find(|&p| admitted_name(name, p))
        else {
            continue;
        };
        let Some(ty) = pointee(parameters) else {
            continue;
        };
        if ty.kind() == "type_identifier" {
            // Dot-imported testing types and identically spelled local aliases
            // need type binding evidence beyond the qualified-import producer.
            if matches!(&source[ty.byte_range()], "T" | "B" | "F" | "M") {
                result.unresolved_bindings.push(ty.byte_range());
            }
            continue;
        }
        if ty.kind() != "qualified_type" {
            continue;
        }
        let (Some(alias), Some(member)) = (
            ty.child_by_field_name("package"),
            ty.child_by_field_name("name"),
        ) else {
            continue;
        };
        let kind = match (prefix, &source[member.byte_range()]) {
            ("Test", "T") => Kind::Test,
            ("Test", "M") if name == "TestMain" => Kind::TestMain,
            ("Benchmark", "B") => Kind::Benchmark,
            ("Fuzz", "F") => Kind::Fuzz,
            _ => continue,
        };
        if node.has_error() && kind != Kind::Test {
            continue;
        }
        match testing_import(alias) {
            Some(true) => {
                if kind == Kind::Test
                    && let Some(receiver) = parameter_name(parameters)
                    && let Some(tree) = subtests::collect(
                        body,
                        receiver,
                        source,
                        &scopes,
                        |ty| {
                            let (Some(alias), Some(member)) = (
                                ty.child_by_field_name("package"),
                                ty.child_by_field_name("name"),
                            ) else {
                                return false;
                            };
                            &source[member.byte_range()] == "T"
                                && testing_import(alias) == Some(true)
                        },
                        &cancelled,
                    )?
                {
                    result.subtests.insert(node.start_byte(), tree);
                }
                result.rows.push(Declaration {
                    kind,
                    name: name.to_owned(),
                    declaration: node.byte_range(),
                    body: body.byte_range(),
                });
            }
            None => result.unresolved_bindings.push(alias.byte_range()),
            _ => {}
        }
    }
    Ok(FileResult::Discovered(Box::new(result)))
}

fn admitted_name(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix).is_some_and(|suffix| {
        suffix
            .chars()
            .next()
            .is_none_or(|r| r.general_category() != GeneralCategory::LowercaseLetter)
    })
}

fn meaningful_children(node: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    (0..node.named_child_count())
        .filter_map(move |i| node.named_child(i as u32))
        .filter(|n| n.kind() != "comment")
}

fn pointee(parameters: Node<'_>) -> Option<Node<'_>> {
    let mut params = meaningful_children(parameters);
    let parameter = params.next()?;
    if parameter.kind() != "parameter_declaration"
        || params.next().is_some()
        || parameter
            .children_by_field_name("name", &mut parameter.walk())
            .count()
            > 1
    {
        return None;
    }
    let ty = parameter.child_by_field_name("type")?;
    if ty.kind() != "pointer_type" {
        return None;
    }
    meaningful_children(ty).next()
}

fn parameter_name(parameters: Node<'_>) -> Option<Node<'_>> {
    meaningful_children(parameters)
        .next()?
        .child_by_field_name("name")
}
