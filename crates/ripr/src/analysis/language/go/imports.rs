//! File-scoped import declarations. Package authority is supplied by the
//! selected project snapshot. This module has no filesystem or Go-tool lookup.
mod spelling;

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ops::Range;

use spelling::{import_path, valid_name};
use tree_sitter::Node;

use ripr_contract::cache_integrity::semantic_digest_for_bytes;

const SCHEMA: &str = "go-imports/1:tree-sitter/0.27.1:go-grammar/0.25.0";

use super::parser::{self, Limit};

/// The caller supplies one immutable snapshot for the importing file and
/// all lookup results. Unknown membership, stale data and unsupported replace
/// directives must produce Unresolved, even when the spelling looks canonical.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Target<'a, Id> {
    Repository { id: &'a Id, declared_name: &'a str },
    External,
    Unresolved,
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Alias<'a> {
    Default,
    Explicit(&'a str),
    Blank,
    Dot,
}

#[derive(Debug)]
pub(super) struct Import<'a, Id> {
    pub span: Range<usize>,
    pub path_span: Range<usize>,
    pub written: &'a str,
    pub path: Option<Cow<'a, str>>,
    pub alias: Alias<'a>,
    pub target: Target<'a, Id>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Limitation {
    MissingProject,
    StaleProject,
    UnresolvedTarget(Range<usize>),
    MalformedSyntax(Range<usize>),
    InvalidAlias(Range<usize>),
    UnsupportedPath(Range<usize>),
    UnknownDefaultName(Range<usize>),
    DuplicateAlias(String),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct ProjectFile<'a, Id> {
    pub file: &'a str,
    pub captured_source: &'a str,
    pub package: &'a Id,
    pub revision: &'a str,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct ImportIdentity<'a, Id> {
    pub file: &'a str,
    pub project: Option<ProjectFile<'a, Id>>,
    pub source_digest: String,
}

#[derive(Debug)]
pub(super) struct FileImports<'a, Id> {
    pub identity: ImportIdentity<'a, Id>,
    source: &'a str,
    pub rows: Vec<Import<'a, Id>>,
    pub limitations: Vec<Limitation>,
    names: BTreeMap<&'a str, Option<usize>>,
    names_complete: bool,
    has_dot: bool,
}

impl<'a, Id> FileImports<'a, Id> {
    /// One registered package name in this file's imports. Resolving any
    /// particular identifier use still requires lexical evidence.
    pub(super) fn registered(&self, name: &str) -> Option<&Import<'a, Id>> {
        if !self.names_complete || (self.has_dot && name.starts_with(char::is_uppercase)) {
            return None;
        }
        let row = &self.rows[(*self.names.get(name)?)?];
        (!matches!(row.target, Target::Unresolved)).then_some(row)
    }

    /// Whether this file proves the name cannot denote any of its imports.
    /// An opaque default/dot/duplicate alias must withhold package fallback.
    pub(super) fn excludes_name(&self, name: &str) -> bool {
        self.names_complete
            && !(self.has_dot && name.starts_with(char::is_uppercase))
            && !self.names.contains_key(name)
    }

    fn limit(&mut self, limitation: Limitation) {
        self.names_complete = false;
        self.limitations.push(limitation);
    }

    fn add(&mut self, spec: Node<'_>, lookup: &impl Fn(&str) -> Target<'a, Id>) {
        if spec.has_error() {
            self.limit(Limitation::MalformedSyntax(spec.byte_range()));
            return;
        }
        let Some(literal) = spec.child_by_field_name("path") else {
            self.limit(Limitation::MalformedSyntax(spec.byte_range()));
            return;
        };
        let written = &self.source[literal.byte_range()];
        let alias = match spec
            .child_by_field_name("name")
            .map(|n| &self.source[n.byte_range()])
        {
            None => Alias::Default,
            Some("_") => Alias::Blank,
            Some(".") => Alias::Dot,
            Some(name) => Alias::Explicit(name),
        };
        if let Alias::Explicit(name) = alias
            && !valid_name(name)
        {
            self.limit(Limitation::InvalidAlias(spec.byte_range()));
        }
        let path = import_path(written);
        if path.is_none() {
            self.limit(Limitation::UnsupportedPath(literal.byte_range()));
        }
        let target = match (&self.identity.project, path.as_deref()) {
            (Some(_), Some(path)) => match lookup(path) {
                Target::Repository { declared_name, .. }
                    if declared_name == "main" || !valid_name(declared_name) =>
                {
                    Target::Unresolved
                }
                target => target,
            },
            _ => Target::Unresolved,
        };
        if matches!(target, Target::Unresolved) && self.identity.project.is_some() && path.is_some()
        {
            self.limitations
                .push(Limitation::UnresolvedTarget(spec.byte_range()));
        }
        self.rows.push(Import {
            span: spec.byte_range(),
            path_span: literal.byte_range(),
            written,
            alias,
            target,
            path,
        });
    }

    fn read_declaration(
        &mut self,
        node: Node<'_>,
        lookup: &impl Fn(&str) -> Target<'a, Id>,
        cancelled: &impl Fn() -> bool,
    ) -> Result<(), Limit> {
        let mut children = node.walk();
        for child in node.named_children(&mut children) {
            match child.kind() {
                "import_spec" => self.add(child, lookup),
                "import_spec_list" => {
                    let mut specs = child.walk();
                    for spec in child.named_children(&mut specs) {
                        if cancelled() {
                            return Err(Limit::Cancelled);
                        }
                        if spec.kind() == "import_spec" {
                            self.add(spec, lookup);
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn index_names(&mut self) {
        // Normalize by path. The original specification and encounter order
        // remain independently recoverable from the byte ranges.
        self.rows.sort_by(|a, b| {
            (&a.path, &a.alias, a.span.start).cmp(&(&b.path, &b.alias, b.span.start))
        });
        for (i, row) in self.rows.iter().enumerate() {
            let name = match (&row.alias, &row.target) {
                (Alias::Blank, _) => continue,
                (Alias::Dot, _) => {
                    self.has_dot = true;
                    continue;
                }
                (Alias::Explicit(name), _) => name,
                (Alias::Default, Target::Repository { declared_name, .. }) => declared_name,
                (Alias::Default, Target::External) if row.path.as_deref() == Some("testing") => {
                    "testing"
                }
                (Alias::Default, Target::External) if row.path.as_deref() == Some("errors") => {
                    "errors"
                }
                (Alias::Default, Target::External) if row.path.as_deref() == Some("fmt") => "fmt",
                (Alias::Default, _) => {
                    self.names_complete = false;
                    self.limitations
                        .push(Limitation::UnknownDefaultName(row.span.clone()));
                    continue;
                }
            };
            // A third occurrence must never rehabilitate a conflicted alias.
            match self.names.entry(name) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(Some(i));
                }
                std::collections::btree_map::Entry::Occupied(mut entry) => {
                    if entry.get_mut().take().is_some() {
                        self.limitations
                            .push(Limitation::DuplicateAlias(name.to_string()));
                    }
                }
            }
        }
    }
}

impl super::GoAdapter<'_> {
    pub(super) fn imports<'a, Id>(
        file: &'a str,
        project: Option<ProjectFile<'a, Id>>,
        source: &'a str,
        lookup: impl Fn(&str) -> Target<'a, Id>,
        cancelled: impl Fn() -> bool,
    ) -> Result<FileImports<'a, Id>, Limit> {
        let tree = parser::bounded_tree(source, &cancelled)?;
        Self::imports_from_tree(file, project, source, tree.root_node(), lookup, cancelled)
    }

    pub(super) fn imports_from_tree<'a, Id>(
        file: &'a str,
        project: Option<ProjectFile<'a, Id>>,
        source: &'a str,
        root: Node<'_>,
        lookup: impl Fn(&str) -> Target<'a, Id>,
        cancelled: impl Fn() -> bool,
    ) -> Result<FileImports<'a, Id>, Limit> {
        let (project, initial_limit) = match project {
            None => (None, Some(Limitation::MissingProject)),
            Some(project)
                if project.file == file
                    && project.captured_source == source
                    && !project.revision.is_empty() =>
            {
                (Some(project), None)
            }
            Some(_) => (None, Some(Limitation::StaleProject)),
        };
        let mut facts = FileImports {
            identity: ImportIdentity {
                file,
                project,
                source_digest: semantic_digest_for_bytes(SCHEMA, source.as_bytes()),
            },
            source,
            rows: Vec::new(),
            limitations: Vec::new(),
            names: BTreeMap::new(),
            names_complete: true,
            has_dot: false,
        };
        if let Some(limit) = initial_limit {
            facts.limit(limit);
        }
        if root.has_error() {
            facts.limit(Limitation::MalformedSyntax(root.byte_range()));
        }
        let mut package_seen = false;
        let mut declarations_seen = false;
        let mut cursor = root.walk();
        for node in root.named_children(&mut cursor) {
            if cancelled() {
                return Err(Limit::Cancelled);
            }
            match node.kind() {
                "comment" => continue,
                "package_clause" if !package_seen && !declarations_seen => {
                    package_seen = true;
                    if !node.named_children(&mut node.walk()).any(|name| {
                        name.kind() == "package_identifier"
                            && valid_name(&source[name.byte_range()])
                    }) {
                        facts.limit(Limitation::MalformedSyntax(node.byte_range()));
                    }
                }
                "import_declaration" => {
                    if !package_seen || declarations_seen {
                        facts.limit(Limitation::MalformedSyntax(node.byte_range()));
                    }
                    facts.read_declaration(node, &lookup, &cancelled)?;
                }
                "const_declaration"
                | "var_declaration"
                | "type_declaration"
                | "function_declaration"
                | "method_declaration" => declarations_seen = true,
                // The grammar also admits top-level statements for snippets.
                // A clean CST alone does not make the source an admitted Go file.
                _ => facts.limit(Limitation::MalformedSyntax(node.byte_range())),
            }
        }
        if !package_seen {
            facts.limit(Limitation::MalformedSyntax(root.byte_range()));
        }
        facts.index_names();
        if cancelled() {
            return Err(Limit::Cancelled);
        }
        Ok(facts)
    }
}

#[cfg(test)]
mod tests;
