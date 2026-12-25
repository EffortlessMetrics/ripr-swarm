//! The textual `macro_rules!` scope one file contributes to others (#6925).
//!
//! A `macro_rules!` is visible after its definition in the same module and
//! in every child module declared after it; `#[macro_use] mod name;` also
//! lets the items after it see the macros the module file defines. The
//! test-generator expander reads one file at a time, so a table whose
//! generator lives in `tests/macros.rs` was never expanded.
//!
//! This module reads one file's top-level definitions and out-of-line `mod`
//! declarations, and splices macro definitions that another file makes
//! visible in front of the file's first item. It resolves nothing across
//! files; the facts pass owns which files that is and refuses what it
//! cannot resolve.

use ra_ap_syntax::ast::{HasAttrs, HasModuleItem, HasName, HasVisibility};
use ra_ap_syntax::{AstNode, SyntaxKind, ast};

use super::nesting::parse_clean_source_file;

/// A top-level `macro_rules!` item, flattened to one line so splicing it in
/// front of a file shifts every later line by the same, known amount.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ScopedMacro {
    pub name: String,
    /// Byte offset of the item in its file; textual scope is ordered by it.
    pub offset: usize,
    pub text: String,
    /// Carries a plain `#[macro_export]`: the macro is also named by the
    /// path `crate::name`, wherever in the crate it is defined.
    pub exported: bool,
}

/// A top-level `use crate::name;` or `use crate::{a, b};` of plain names,
/// with no attribute, rename, nesting or glob.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ScopedUse {
    pub names: Vec<String>,
    /// Byte range of the whole item.
    pub start: usize,
    pub end: usize,
    /// For a group, each name with the byte range of its identifier and the
    /// comma that follows it, so one name can be blanked and the rest kept.
    pub members: Vec<(String, usize, usize)>,
}

/// A top-level out-of-line `mod name;`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ScopedModule {
    pub name: String,
    pub offset: usize,
    /// `#[macro_use]`: the macros the module file defines stay in scope
    /// after the declaration.
    pub macro_use: bool,
    /// Carries no attribute but `macro_use`, `cfg(test)`, `allow`, `warn`,
    /// `deny` or `doc`. A `#[path]`, another `cfg` or a `cfg_attr` can
    /// change which file the module is or whether it exists at all.
    pub plain: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct MacroScope {
    pub macros: Vec<ScopedMacro>,
    pub modules: Vec<ScopedModule>,
    pub uses: Vec<ScopedUse>,
    /// `use crate::name;` items written directly inside an inline module, at
    /// any depth (#12886). Such an import names the macro for that module's
    /// own items only, never for the file's top level or a child module.
    pub module_uses: Vec<ScopedUse>,
    /// Every `macro_rules!` name defined anywhere in the file, nested ones
    /// included. A module-scoped import of a name the file also defines
    /// textually is not resolved.
    pub defined_anywhere: std::collections::BTreeSet<String>,
    /// `macro_export` is spelled somewhere this scope does not list as a
    /// plain exported top-level macro (inside a module or function, behind a
    /// `cfg`, with arguments, in a macro body). That macro is named by a
    /// crate path from anywhere, so a resolver that imports by path refuses.
    pub export_opaque: bool,
    /// A definition this scope could not list (a token spanning lines) or a
    /// `#[macro_use]` inline module whose macros it does not list. Either can
    /// shadow a name the listed definitions carry, so a resolver that reads
    /// this file refuses to import.
    pub opaque: bool,
}

/// The top-level definitions and module declarations of `source`. `None`
/// when it does not parse cleanly.
pub(crate) fn macro_scope(source: &str) -> Option<MacroScope> {
    let parse = parse_clean_source_file(source)?;
    let mut scope = MacroScope::default();
    for item in parse.tree().items() {
        let offset = usize::from(item.syntax().text_range().start());
        match item {
            ast::Item::MacroRules(rule) => {
                let Some(name) = rule.name().map(|name| name.text().to_string()) else {
                    continue;
                };
                let (exported, plain) = macro_attributes(&rule);
                if exported && !plain {
                    scope.export_opaque = true;
                }
                match flatten(rule.syntax()) {
                    Some(text) => scope.macros.push(ScopedMacro {
                        name,
                        offset,
                        text,
                        exported: exported && plain,
                    }),
                    None => scope.opaque = true,
                }
            }
            ast::Item::Module(module)
                if module.item_list().is_some() && module_attributes(&module).0 =>
            {
                scope.opaque = true;
            }
            ast::Item::Module(module) if module.item_list().is_some() => {}
            ast::Item::Module(module) => {
                let Some(name) = module.name().map(|name| name.text().to_string()) else {
                    continue;
                };
                let (macro_use, plain) = module_attributes(&module);
                scope.modules.push(ScopedModule {
                    name,
                    offset,
                    macro_use,
                    plain,
                });
            }
            ast::Item::Use(item) => {
                if let Some((names, members)) = crate_path_import(&item) {
                    let range = item.syntax().text_range();
                    scope.uses.push(ScopedUse {
                        names,
                        start: usize::from(range.start()),
                        end: usize::from(range.end()),
                        members,
                    });
                }
            }
            _ => {}
        }
    }
    for module in parse
        .syntax_node()
        .descendants()
        .filter_map(ast::Module::cast)
    {
        let Some(items) = module.item_list() else {
            continue;
        };
        for item in items.items() {
            if let ast::Item::Use(item) = item
                && let Some((names, members)) = crate_path_import(&item)
            {
                let range = item.syntax().text_range();
                scope.module_uses.push(ScopedUse {
                    names,
                    start: usize::from(range.start()),
                    end: usize::from(range.end()),
                    members,
                });
            }
        }
    }
    scope.defined_anywhere = parse
        .syntax_node()
        .descendants()
        .filter_map(ast::MacroRules::cast)
        .filter_map(|rule| rule.name().map(|name| name.text().to_string()))
        .collect();
    let spelled = parse
        .syntax_node()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.kind() == SyntaxKind::IDENT && token.text() == "macro_export")
        .count();
    let listed = scope.macros.iter().filter(|scoped| scoped.exported).count();
    scope.export_opaque |= spelled != listed;
    Some(scope)
}

/// How `source` calls one macro: bare (`name!`) or by the path
/// `crate::name!`, at the file's top level or nested.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct GeneratorCalls {
    pub bare: bool,
    /// A bare call inside an inline module or function. A `use` is not
    /// visible in a child module, so a macro named by one reaches none.
    pub nested_bare: bool,
    /// A bare call inside an inline module. A bare call in a function of the
    /// file's own top level still sees the file's top-level `use` items.
    pub nested_in_module: bool,
    /// A bare call whose nearest enclosing inline module does not itself
    /// hold `use crate::name;` for the called name, or a bare call outside
    /// every inline module (#12886). When this is false and some call is
    /// bare, every bare call is named by its own module's import.
    pub module_unimported: bool,
    /// Byte range of the `crate::` in front of each top-level `crate::name!`.
    pub crate_prefixes: Vec<(usize, usize)>,
}

/// The calls `source` makes to each of `names`, keyed by name. Only a bare
/// `name!` and a top-level `crate::name!` are recorded; any other path (a
/// different macro by that name) is not this expander's to resolve. `None`
/// when `source` does not parse cleanly.
pub(crate) fn generator_calls(
    source: &str,
    names: &std::collections::BTreeSet<String>,
) -> Option<std::collections::BTreeMap<String, GeneratorCalls>> {
    let parse = parse_clean_source_file(source)?;
    let mut calls = std::collections::BTreeMap::<String, GeneratorCalls>::new();
    // `use crate::name;` names held directly by each inline module, keyed by
    // the module's start offset and collected once per module, so a module
    // with many bare calls is scanned once rather than once per call.
    let mut module_imports =
        std::collections::BTreeMap::<usize, std::collections::BTreeSet<String>>::new();
    for call in parse
        .syntax_node()
        .descendants()
        .filter_map(ast::MacroCall::cast)
    {
        let Some(path) = call.path() else {
            continue;
        };
        let Some(name) = path
            .segment()
            .and_then(|segment| segment.name_ref())
            .map(|name| name.text().to_string())
            .filter(|name| names.contains(name))
        else {
            continue;
        };
        let top_level = call
            .syntax()
            .parent()
            .is_some_and(|parent| parent.kind() == SyntaxKind::SOURCE_FILE);
        let entry = calls.entry(name.clone()).or_default();
        match path.qualifier() {
            None => {
                entry.bare = true;
                entry.nested_bare |= !top_level;
                entry.nested_in_module |= call
                    .syntax()
                    .ancestors()
                    .any(|ancestor| ast::Module::can_cast(ancestor.kind()));
                if !entry.module_unimported {
                    let imported_by_own_module = call
                        .syntax()
                        .ancestors()
                        .find_map(ast::Module::cast)
                        .is_some_and(|module| {
                            module_imports
                                .entry(usize::from(module.syntax().text_range().start()))
                                .or_insert_with(|| crate_path_imported_names(&module))
                                .contains(&name)
                        });
                    entry.module_unimported = !imported_by_own_module;
                }
            }
            Some(qualifier) if top_level && qualifier.qualifier().is_none() => {
                let head: String = qualifier
                    .syntax()
                    .text()
                    .to_string()
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .collect();
                let segment_start = path
                    .segment()
                    .map(|s| usize::from(s.syntax().text_range().start()));
                if head == "crate"
                    && let Some(end) = segment_start
                {
                    entry
                        .crate_prefixes
                        .push((usize::from(path.syntax().text_range().start()), end));
                }
            }
            Some(_) => {}
        }
    }
    Some(calls)
}

/// The plain names a `use crate::..` item imports, with each member's byte
/// span.
type CratePathImport = (Vec<String>, Vec<(String, usize, usize)>);

/// Every name a `use crate::name;` item written directly in `module` imports.
fn crate_path_imported_names(module: &ast::Module) -> std::collections::BTreeSet<String> {
    module
        .item_list()
        .into_iter()
        .flat_map(|items| items.items())
        .filter_map(|item| match item {
            ast::Item::Use(item) => crate_path_import(&item).map(|(names, _)| names),
            _ => None,
        })
        .flatten()
        .collect()
}

/// The names of an attribute-free `use crate::name;` or `use crate::{a, b};`,
/// and for the group form each member's byte range.
fn crate_path_import(item: &ast::Use) -> Option<CratePathImport> {
    if item.attrs().next().is_some() {
        return None;
    }
    let tree = item.use_tree()?;
    if tree.rename().is_some() || tree.star_token().is_some() {
        return None;
    }
    let plain = |name: &str| {
        !name.is_empty()
            && !matches!(name, "self" | "super" | "crate")
            && name
                .chars()
                .all(|c| crate::analysis::is_name_letter(c) || c == '_')
    };
    let squeeze =
        |text: String| -> String { text.chars().filter(|c| !c.is_whitespace()).collect() };
    let Some(list) = tree.use_tree_list() else {
        let text = squeeze(tree.path()?.syntax().text().to_string());
        let (head, name) = text.split_once("::")?;
        let identifier = plain(name) && !name.contains("::");
        return (head == "crate" && identifier).then(|| (vec![name.to_string()], Vec::new()));
    };
    // A group's rewrite would drop a visibility, so only private groups.
    if item.visibility().is_some() || squeeze(tree.path()?.syntax().text().to_string()) != "crate" {
        return None;
    }
    let mut members = Vec::new();
    let mut pending: Option<(String, usize)> = None;
    for element in list.syntax().children_with_tokens() {
        match element {
            ra_ap_syntax::NodeOrToken::Node(node) => {
                let member = ast::UseTree::cast(node)?;
                if member.rename().is_some()
                    || member.star_token().is_some()
                    || member.use_tree_list().is_some()
                    || pending.is_some()
                {
                    return None;
                }
                let name = squeeze(member.path()?.syntax().text().to_string());
                if !plain(&name) {
                    return None;
                }
                pending = Some((name, usize::from(member.syntax().text_range().start())));
            }
            ra_ap_syntax::NodeOrToken::Token(token) if token.kind() == SyntaxKind::COMMA => {
                let (name, start) = pending.take()?;
                members.push((name, start, usize::from(token.text_range().end())));
            }
            ra_ap_syntax::NodeOrToken::Token(_) => {}
        }
    }
    if let Some((name, start)) = pending {
        // The last member has no comma after it; a preceding comma stays as
        // a trailing one when it is blanked, so its range ends at the name.
        let end = list
            .syntax()
            .children()
            .filter_map(ast::UseTree::cast)
            .last()
            .map(|last| usize::from(last.syntax().text_range().end()))?;
        members.push((name, start, end));
    }
    let names: Vec<String> = members.iter().map(|(name, ..)| name.clone()).collect();
    let distinct: std::collections::BTreeSet<&String> = names.iter().collect();
    (!names.is_empty() && distinct.len() == names.len()).then_some((names, members))
}

/// Whether the macro is `#[macro_export]`, and whether every attribute it
/// carries is one that cannot change whether or where it exists.
fn macro_attributes(rule: &ast::MacroRules) -> (bool, bool) {
    let mut exported = false;
    let mut plain = true;
    for attr in rule.attrs() {
        let text: String = attr
            .syntax()
            .text()
            .to_string()
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        let inner = text
            .strip_prefix("#[")
            .and_then(|rest| rest.strip_suffix(']'))
            .unwrap_or("?");
        match inner {
            "macro_export" => exported = true,
            other
                if ["allow(", "warn(", "deny(", "doc"]
                    .iter()
                    .any(|p| other.starts_with(p)) => {}
            _ => plain = false,
        }
    }
    (exported, plain)
}

/// Byte offset of the first `name!` token pair in the code (not a comment or
/// a literal, and not the tail of a longer identifier) for any `names`.
pub(crate) fn first_macro_call(
    source: &str,
    names: &std::collections::BTreeSet<String>,
) -> Option<usize> {
    // A `name!` token pair needs the name's text in the source, so a file that
    // mentions no generator at all skips the parse and the token walk (#10809).
    // A text hit is only a candidate: the walk below still decides.
    if !names.iter().any(|name| source.contains(name.as_str())) {
        return None;
    }
    let parse = parse_clean_source_file(source)?;
    let mut previous: Option<ra_ap_syntax::SyntaxToken> = None;
    for token in parse
        .syntax_node()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        // A definition's body is a template, not an invocation.
        .filter(|token| {
            !token
                .parent_ancestors()
                .any(|node| matches!(node.kind(), SyntaxKind::MACRO_RULES | SyntaxKind::MACRO_DEF))
        })
    {
        if token.kind() == SyntaxKind::BANG
            && let Some(name) = previous.as_ref().filter(|p| p.kind() == SyntaxKind::IDENT)
            && names.contains(name.text())
        {
            return Some(usize::from(name.text_range().start()));
        }
        previous = Some(token);
    }
    None
}

fn module_attributes(module: &ast::Module) -> (bool, bool) {
    let mut macro_use = false;
    let mut plain = true;
    for attr in module.attrs() {
        let text: String = attr
            .syntax()
            .text()
            .to_string()
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        let inner = text
            .strip_prefix("#[")
            .and_then(|rest| rest.strip_suffix(']'))
            .unwrap_or("?");
        match inner {
            "macro_use" => macro_use = true,
            "cfg(test)" => {}
            other
                if ["allow(", "warn(", "deny(", "doc"]
                    .iter()
                    .any(|p| other.starts_with(p)) => {}
            _ => plain = false,
        }
    }
    (macro_use, plain)
}

/// The node's code on one line: comments dropped, each run of whitespace a
/// single space. `None` when a token itself spans lines (a string literal),
/// which would move every later line.
fn flatten(node: &ra_ap_syntax::SyntaxNode) -> Option<String> {
    let mut text = String::new();
    for token in node
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
    {
        match token.kind() {
            SyntaxKind::COMMENT => {
                if !text.ends_with(' ') {
                    text.push(' ');
                }
            }
            SyntaxKind::WHITESPACE => {
                if !text.ends_with(' ') {
                    text.push(' ');
                }
            }
            _ => {
                if token.text().contains('\n') {
                    return None;
                }
                text.push_str(token.text());
            }
        }
    }
    Some(text.trim().to_string())
}

/// `source` with `imported` (one line of definitions) inserted in front of
/// its first item, so the definitions precede every invocation and follow
/// any inner attribute. The result has exactly one more line break than the
/// text it replaces, before the first item. `None` when `source` does not
/// parse cleanly or has no item.
pub(crate) fn splice_imported_macros(source: &str, imported: &ImportedMacros) -> Option<String> {
    if imported.definitions.contains('\n') {
        return None;
    }
    let parse = parse_clean_source_file(source)?;
    let first = parse.tree().items().next()?;
    let offset = usize::from(first.syntax().text_range().start());
    let mut body = source.to_string();
    // `use crate::name;` named the macro by path; the definition now precedes
    // the file, so the import is blanked (newlines kept) instead of left to
    // read as a second, ambiguous source of the same name.
    let blank = |body: &mut String, start: usize, end: usize| -> Option<()> {
        let blanked: String = source
            .get(start..end)?
            .chars()
            .flat_map(|c| {
                // One space per byte keeps every later byte range valid.
                let fill = if c == '\n' { '\n' } else { ' ' };
                std::iter::repeat_n(fill, c.len_utf8())
            })
            .collect();
        body.replace_range(start..end, &blanked);
        Some(())
    };
    if !imported.path_imports.is_empty()
        && let Some(scope) = macro_scope(source)
    {
        for import in scope.uses.iter().chain(&scope.module_uses) {
            let hoisted = |name: &String| imported.path_imports.contains(name);
            if import.names.iter().all(hoisted) {
                blank(&mut body, import.start, import.end)?;
            } else {
                // The rest of a group stays imported; a comma left behind by
                // the last member is a valid trailing comma.
                for (name, start, end) in &import.members {
                    if hoisted(name) {
                        blank(&mut body, *start, *end)?;
                    }
                }
            }
        }
    }
    for &(start, end) in &imported.blanked_prefixes {
        blank(&mut body, start, end)?;
    }
    let mut spliced = String::with_capacity(body.len() + imported.definitions.len() + 1);
    spliced.push_str(body.get(..offset)?);
    spliced.push_str(&imported.definitions);
    spliced.push('\n');
    spliced.push_str(body.get(offset..)?);
    Some(spliced)
}

/// What a file sees from other files (#6925): one line of `macro_rules!`
/// items, and the names among them that the file also spells as a top-level
/// `use crate::name;` (a `#[macro_export]` macro named by path).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ImportedMacros {
    pub definitions: String,
    pub path_imports: Vec<String>,
    /// Byte ranges of `crate::` in front of top-level `crate::name!` calls
    /// the definitions answer; blanked so the call reads as the textual one.
    pub blanked_prefixes: Vec<(usize, usize)>,
}

impl ImportedMacros {
    pub(crate) fn is_empty(&self) -> bool {
        self.definitions.is_empty()
    }
}

/// Lines `splice_imported_macros` adds before any item.
pub(crate) const SPLICED_LINES: usize = 1;

#[cfg(test)]
mod tests;
