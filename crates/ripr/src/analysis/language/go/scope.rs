//! File-local lexical facts. The caller supplies already-admitted enclosing
//! identities for this file/package/build context. All ranges are UTF-8 bytes.
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use sha2::{Digest, Sha256};

use super::{imports::FileImports, parser};
mod project;

pub(crate) const SCHEMA_VERSION: u32 = 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Kind {
    Function,
    Type,
    TypeParameter,
    Receiver,
    Parameter,
    Result,
    Const,
    Var,
    Short,
    Range,
    TypeSwitch,
    Receive,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Binding {
    pub(crate) kind: Kind,
    pub(crate) declaration: Range<usize>,
    // In a type switch, each case declares a different variable at the same guard token.
    pub(crate) block: Range<usize>,
    pub(crate) visible_from: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Enclosing<'a> {
    Import {
        path: &'a str,
        declaration: Range<usize>,
    },
    OtherFile {
        path: &'a str,
        declaration: Range<usize>,
    },
    Predeclared,
    Absent,
    Limited,
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Owner<'a> {
    Declared(&'a Binding),
    Enclosing(Enclosing<'a>),
    Limited(Limitation),
    NotAUse,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Limitation {
    DamagedSyntax,
    ConflictingDeclarations,
    EnclosingAuthority,
    CompositeKey,
}

#[derive(Default, Debug, Eq, PartialEq)]
struct Block<'s> {
    span: Range<usize>,
    parent: Option<usize>,
    children: Vec<usize>,
    declarations: BTreeMap<&'s str, Vec<Binding>>,
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) struct CacheKey {
    schema: u32,
    source: [u8; 32],
    enclosing: [u8; 32],
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) struct ScopeFacts<'s> {
    source: &'s str,
    blocks: Vec<Block<'s>>,
    uses: BTreeSet<(usize, usize)>,
    ambiguous_keys: BTreeSet<(usize, usize)>,
    damage: Vec<Range<usize>>,
    pub(super) damaged_callbacks: BTreeMap<usize, Vec<Range<usize>>>,
    incomplete_package: bool,
}

impl<'s> ScopeFacts<'s> {
    pub(super) fn collect_from_tree(
        source: &'s str,
        root: tree_sitter::Node<'_>,
        cancelled: impl Fn() -> bool,
    ) -> Result<Self, parser::Limit> {
        project::collect(source, root, cancelled)
    }

    pub(crate) fn collect(
        source: &'s str,
        cancelled: impl Fn() -> bool,
    ) -> Result<Self, parser::Limit> {
        let tree = parser::bounded_tree(source, &cancelled)?;
        Self::collect_from_tree(source, tree.root_node(), cancelled)
    }

    /// The caller supplies the versioned identity of the accepted import and
    /// build-context-qualified package facts, including the current file identity.
    pub(crate) fn cache_key(&self, enclosing_digest: [u8; 32]) -> CacheKey {
        CacheKey {
            schema: SCHEMA_VERSION,
            source: Sha256::digest(self.source.as_bytes()).into(),
            enclosing: enclosing_digest,
        }
    }

    pub(crate) fn package_declarations(
        &self,
    ) -> Result<impl Iterator<Item = (&str, &Binding)>, Limitation> {
        if self.incomplete_package {
            return Err(Limitation::DamagedSyntax);
        }
        Ok(self.blocks[0]
            .declarations
            .iter()
            .flat_map(|(name, bindings)| bindings.iter().map(move |binding| (*name, binding))))
    }

    /// Prepare the enclosing-name lookup for *import* queries once per file.
    /// A failed registration supplies no import authority. Other enclosing
    /// interpretations (e.g. a package function) require their own evidence.
    pub(super) fn import_lookup<'a, Id>(
        &self,
        file: &str,
        project_revision: &str,
        imports: &'a FileImports<'_, Id>,
    ) -> impl Fn(&str) -> Enclosing<'a> + use<'a, Id> {
        let current = imports.identity.file == file
            && imports.identity.project.as_ref().is_some_and(|p| {
                p.revision == project_revision && p.captured_source == self.source
            });
        move |name| {
            if current
                && let Some(row) = imports.registered(name)
                && let Some(path) = row.path.as_deref()
            {
                return Enclosing::Import {
                    path,
                    declaration: row.span.clone(),
                };
            }
            Enclosing::Limited
        }
    }

    /// Resolve a parser name-use span, deferring an unshadowed name to the
    /// caller's file imports, other package files and universe.
    pub(crate) fn owner_at<'a>(
        &'a self,
        span: Range<usize>,
        enclosing: impl FnOnce(&str) -> Enclosing<'a>,
    ) -> Owner<'a> {
        if self
            .damage
            .iter()
            .any(|d| d.contains(&span.start) || (d.is_empty() && d.start == span.start))
        {
            return Owner::Limited(Limitation::DamagedSyntax);
        }
        if self.ambiguous_keys.contains(&(span.start, span.end)) {
            return Owner::Limited(Limitation::CompositeKey);
        }
        if !self.uses.contains(&(span.start, span.end)) {
            return Owner::NotAUse;
        }
        let name = &self.source[span.clone()];
        let mut block = 0;
        loop {
            let children = &self.blocks[block].children;
            let count = children.partition_point(|&id| self.blocks[id].span.start <= span.start);
            match count.checked_sub(1).map(|i| children[i]) {
                Some(child) if self.blocks[child].span.contains(&span.start) => block = child,
                _ => break,
            }
        }
        loop {
            let scope = &self.blocks[block];
            let mut matches = scope
                .declarations
                .get(name)
                .into_iter()
                .flatten()
                .filter(|b| b.visible_from <= span.start);
            let found = matches.next();
            if matches.next().is_some() {
                return Owner::Limited(Limitation::ConflictingDeclarations);
            }
            if let Some(parent) = scope.parent {
                if let Some(binding) = found {
                    return Owner::Declared(binding);
                }
                block = parent;
                continue;
            }
            if self.incomplete_package {
                return Owner::Limited(Limitation::DamagedSyntax);
            }
            return match (found, enclosing(name)) {
                (_, Enclosing::Limited) => Owner::Limited(Limitation::EnclosingAuthority),
                (Some(_), Enclosing::Import { .. } | Enclosing::OtherFile { .. }) => {
                    Owner::Limited(Limitation::ConflictingDeclarations)
                }
                (Some(binding), _) => Owner::Declared(binding),
                (None, outer) => Owner::Enclosing(outer),
            };
        }
    }
}
