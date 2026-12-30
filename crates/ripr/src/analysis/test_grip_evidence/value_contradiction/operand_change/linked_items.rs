//! #21792: the items of another file of the crate that the owner names.
//!
//! `n * K` under `use crate::limits::K;` is read by the value `limits.rs` gives
//! `K`. The owner's file is handed on with that constant written at its end and
//! the import taken out, so every reading of the file finds it as if it stood
//! there. A plain function and a struct are carried over the same way.
//!
//! An item is carried over when the file says where it comes from (`crate::`,
//! `super::`, `self::` or a module it declares), each module on the way is a
//! plain `mod name;`, the diff leaves the item's file alone, and everything the
//! item itself names is `std`'s or can come along. Any other name stays as it
//! was, and an evaluation that meets it gives no answer.

use super::constants::{has_one_meaning, path_of, touches};
use super::{count_name_tokens, parse_clean_source_file_memoized};
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode, SyntaxToken, TextRange, ast,
    ast::{HasAttrs, HasModuleItem, HasName, HasVisibility},
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// What an import's name is changed to once its item is carried over.
const TAKEN_OUT: &str = "carried_over_below";
/// How many items one file is given.
const MAX_ITEMS: usize = 16;
/// Names an item may use that no file of the crate declares.
const STD_NAMES: [&str; 25] = [
    "bool", "char", "str", "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64",
    "i128", "isize", "f32", "f64", "String", "Vec", "Option", "Some", "None", "Result", "Ok",
    "Err",
];

/// The files the owner's file may take an item from.
pub(in crate::analysis) struct CrateFiles<'a> {
    /// The owner's file.
    pub(in crate::analysis) file: &'a Path,
    pub(in crate::analysis) source: &'a str,
    /// The lines the diff adds or removes in it.
    pub(in crate::analysis) changed: &'a [usize],
    /// The lines it lost outside the owner. A name one of them spells may have
    /// had another meaning before.
    pub(in crate::analysis) lost: &'a [&'a str],
    /// The text of another file that the diff leaves alone.
    pub(in crate::analysis) untouched: &'a dyn Fn(&Path) -> Option<&'a str>,
}

impl<'a> CrateFiles<'a> {
    /// The owner's file with each item of another file that one of `texts`
    /// (the owner before and after the change) names put at its end. `None`
    /// when there is no such item.
    pub(in crate::analysis) fn with_carried_items(&self, texts: &[&str]) -> Option<String> {
        let named: BTreeSet<Vec<&str>> = texts
            .iter()
            .flat_map(|text| paths_in(text))
            .filter(|path| {
                !path.iter().any(|name| {
                    self.lost
                        .iter()
                        .any(|line| count_name_tokens(line, name) > 0)
                })
            })
            .collect();
        // Most files name nothing of another one.
        let root = SourceRoot::of(self)?;
        let parse = parse_clean_source_file_memoized(self.source)?;
        let tree = parse.tree();
        let mut carried = Carried::default();
        for import in root.imports(&tree) {
            match &import.name {
                Some(name) => {
                    let taken = named.iter().any(|path| path.as_slice() == [name.text()])
                        && carried.take(&root, &import.module, name.text(), None);
                    let mut module = import.module.clone();
                    module.push(name.text().to_string());
                    if taken || carried.take_named_by(&root, &module, name.text(), &named) {
                        carried.out.push(name.text_range());
                    }
                }
                None => {
                    for path in &named {
                        if let [name] = path.as_slice()
                            && !declares_or_imports(tree.syntax(), name)
                            && root.a_glob_brings(&import.module, name)
                        {
                            carried.take(&root, &import.module, name, None);
                        }
                    }
                }
            }
        }
        for module in tree.items().filter_map(plain_module) {
            let Some(name) = module.name() else { continue };
            let text = name.text().to_string();
            let mut path = root.here.clone();
            path.push(text.clone());
            if !touches(self.source, module.syntax(), self.changed)
                && carried.take_named_by(&root, &path, &text, &named)
            {
                carried.out.push(name.syntax().text_range());
            }
        }
        carried.written_into(self.source)
    }
}

/// The directory of a crate's files, and where the owner's file stands in it.
struct SourceRoot<'a, 'b> {
    files: &'b CrateFiles<'a>,
    directory: PathBuf,
    here: Vec<String>,
}

/// One name, or every name, the owner's file imports from a module.
struct Import {
    module: Vec<String>,
    /// `None` for a glob.
    name: Option<SyntaxToken>,
}

impl<'a, 'b> SourceRoot<'a, 'b> {
    fn of(files: &'b CrateFiles<'a>) -> Option<Self> {
        let names: Vec<&str> = files
            .file
            .components()
            .map(|part| part.as_os_str().to_str())
            .collect::<Option<_>>()?;
        let mut sources = (0..names.len()).filter(|at| names.get(*at) == Some(&"src"));
        let (at, None) = (sources.next()?, sources.next()) else {
            return None;
        };
        let (last, directories) = names.get(at + 1..)?.split_last()?;
        let mut here: Vec<String> = directories.iter().map(|name| name.to_string()).collect();
        // Each file of `src/bin` is a crate of its own.
        if here.first().is_some_and(|name| name == "bin") {
            return None;
        }
        let stem = last.strip_suffix(".rs")?;
        if !(stem == "mod" || here.is_empty() && matches!(stem, "lib" | "main")) {
            here.push(stem.to_string());
        }
        let root = Self {
            files,
            directory: names.iter().take(at + 1).collect(),
            here,
        };
        let (file, _) = root.module(&root.here)?;
        (file == files.file).then_some(root)
    }

    /// The text of `path`: the owner's, or one the diff leaves alone.
    fn text(&self, path: &Path) -> Option<&'a str> {
        if path == self.files.file {
            Some(self.files.source)
        } else {
            (self.files.untouched)(path)
        }
    }

    /// The file of the module `path`, each step declared by a plain
    /// `mod name;` of the one before.
    fn module(&self, path: &[String]) -> Option<(PathBuf, &'a str)> {
        let mut directory = self.directory.clone();
        let mut parents: Vec<(PathBuf, &str)> = ["lib.rs", "main.rs"]
            .iter()
            .filter_map(|name| {
                let file = directory.join(name);
                let text = self.text(&file)?;
                Some((file, text))
            })
            .collect();
        for name in path {
            let mut declared = false;
            for (file, text) in &parents {
                let parse = parse_clean_source_file_memoized(text)?;
                for item in parse.tree().items() {
                    if !matches!(&item, ast::Item::Module(module)
                        if module.name().is_some_and(|of| of.text() == name))
                    {
                        continue;
                    }
                    let module = plain_module(item)?;
                    if file == self.files.file && touches(text, module.syntax(), self.files.changed)
                    {
                        return None;
                    }
                    declared = true;
                }
            }
            if !declared {
                return None;
            }
            let mut files = [
                directory.join(format!("{name}.rs")),
                directory.join(name).join("mod.rs"),
            ]
            .into_iter()
            .filter_map(|file| {
                let text = self.text(&file)?;
                Some((file, text))
            });
            let (Some(only), None) = (files.next(), files.next()) else {
                return None;
            };
            parents = vec![only];
            directory.push(name);
        }
        let only = parents.pop()?;
        parents.is_empty().then_some(only)
    }

    /// Whether a glob import of `module` brings `name` in: a private item only
    /// reaches the modules inside its own.
    fn a_glob_brings(&self, module: &[String], name: &str) -> bool {
        self.here.starts_with(module)
            || self
                .module(module)
                .and_then(|(_, text)| parse_clean_source_file_memoized(text))
                .is_some_and(|parse| {
                    parse.tree().items().any(|item| {
                        let (of, visible) = match &item {
                            ast::Item::Const(item) => (item.name(), item.visibility()),
                            ast::Item::Fn(item) => (item.name(), item.visibility()),
                            ast::Item::Struct(item) => (item.name(), item.visibility()),
                            ast::Item::Enum(item) => (item.name(), item.visibility()),
                            _ => return false,
                        };
                        visible.is_some() && of.is_some_and(|of| of.text() == name)
                    })
                })
    }

    /// The module `path` names from the top of the owner's file.
    fn named_from_here(&self, path: &[String], tree: &ast::SourceFile) -> Option<Vec<String>> {
        let first = path.first()?;
        let mut module = match first.as_str() {
            "crate" => Vec::new(),
            "self" | "super" => self.here.clone(),
            _ => {
                let declared = tree
                    .items()
                    .filter_map(plain_module)
                    .any(|module| module.name().is_some_and(|name| name.text() == *first));
                if !declared {
                    return None;
                }
                let mut module = self.here.clone();
                module.push(first.clone());
                module
            }
        };
        if first == "super" {
            module.pop()?;
        }
        for name in path.iter().skip(1) {
            match name.as_str() {
                "super" => {
                    module.pop()?;
                }
                _ => module.push(name.clone()),
            }
        }
        Some(module)
    }

    /// What the top of the owner's file imports from the crate, on lines the
    /// diff leaves alone.
    fn imports(&self, tree: &ast::SourceFile) -> Vec<Import> {
        let mut leaves = Vec::new();
        for item in tree.items() {
            if let ast::Item::Use(import) = item
                && import.attrs().next().is_none()
                && !touches(self.files.source, import.syntax(), self.files.changed)
                && let Some(tree) = import.use_tree()
            {
                leaves_of(&tree, &[], &mut leaves);
            }
        }
        leaves
            .into_iter()
            .filter_map(|(path, name)| {
                Some(Import {
                    module: self.named_from_here(&path, tree)?,
                    name,
                })
            })
            .collect()
    }
}

/// Every name and glob of a `use`, with the path before it. A renamed one is
/// left out.
fn leaves_of(
    tree: &ast::UseTree,
    before: &[String],
    leaves: &mut Vec<(Vec<String>, Option<SyntaxToken>)>,
) {
    let mut path = before.to_vec();
    if let Some(own) = tree.path() {
        path.extend(
            own.segments()
                .map(|segment| segment.syntax().text().to_string()),
        );
    }
    if let Some(list) = tree.use_tree_list() {
        for tree in list.use_trees() {
            leaves_of(&tree, &path, leaves);
        }
    } else if tree.star_token().is_some() {
        leaves.push((path, None));
    } else if tree.rename().is_none()
        && let Some(name) = tree
            .path()
            .and_then(|path| path.segment()?.name_ref()?.ident_token())
    {
        path.pop();
        leaves.push((path, Some(name)));
    }
}

/// `mod name;` with no attribute that may move it or leave it out.
fn plain_module(item: ast::Item) -> Option<ast::Module> {
    let ast::Item::Module(module) = item else {
        return None;
    };
    (module.item_list().is_none()
        && module.attrs().all(|attribute| {
            attribute
                .simple_name()
                .is_some_and(|name| matches!(name.as_str(), "doc" | "allow" | "expect"))
        }))
    .then_some(module)
}

/// Whether `file` declares or imports `name` anywhere.
fn declares_or_imports(file: &SyntaxNode, name: &str) -> bool {
    file.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.text() == name)
        .any(|token| {
            token.parent().is_some_and(|parent| {
                ast::Name::can_cast(parent.kind())
                    || parent
                        .ancestors()
                        .any(|node| ast::UseTree::can_cast(node.kind()))
            })
        })
}

/// The items carried over so far.
#[derive(Default)]
struct Carried {
    /// Each item's text, by the module it is written into and its name.
    items: BTreeMap<(Option<String>, String), (PathBuf, String)>,
    /// The names to take out of the owner's file.
    out: Vec<TextRange>,
}

impl Carried {
    /// Carry `name` of `module` over, with what it names itself. Into the
    /// module `within` of the owner's file, or its top.
    fn take(
        &mut self,
        root: &SourceRoot<'_, '_>,
        module: &[String],
        name: &str,
        within: Option<&str>,
    ) -> bool {
        let Some((file, text)) = root
            .module(module)
            .filter(|(file, _)| file != root.files.file)
        else {
            return false;
        };
        let Some(parse) = parse_clean_source_file_memoized(text) else {
            return false;
        };
        let tree = parse.tree();
        let mut taken: BTreeMap<String, String> = BTreeMap::new();
        let mut wanted = vec![name.to_string()];
        while let Some(next) = wanted.pop() {
            if taken.contains_key(&next) {
                continue;
            }
            // A name the item brings along must be new to the owner's file.
            if next != name && (within.is_some() || count_name_tokens(root.files.source, &next) > 0)
            {
                return false;
            }
            let Some((item, needs)) = item_named(&tree, &next) else {
                return false;
            };
            taken.insert(next, item);
            wanted.extend(needs);
        }
        let within = within.map(str::to_string);
        let known = |name: &String| self.items.get(&(within.clone(), name.clone()));
        let clash = taken
            .keys()
            .any(|name| known(name).is_some_and(|(from, _)| *from != file));
        if clash || self.items.len() + taken.len() > MAX_ITEMS {
            return false;
        }
        for (name, item) in taken {
            self.items
                .insert((within.clone(), name), (file.clone(), item));
        }
        true
    }

    /// Carry over the items `named` reads as `local::name`, where `local` is
    /// the owner's file's name for `module`.
    fn take_named_by(
        &mut self,
        root: &SourceRoot<'_, '_>,
        module: &[String],
        local: &str,
        named: &BTreeSet<Vec<&str>>,
    ) -> bool {
        let mut any = false;
        for path in named {
            if let [of, name] = path.as_slice()
                && *of == local
            {
                any |= self.take(root, module, name, Some(local));
            }
        }
        any
    }

    fn written_into(mut self, source: &str) -> Option<String> {
        if self.items.is_empty() {
            return None;
        }
        self.out.sort_by_key(|range| range.start());
        let mut text = source.to_string();
        for range in self.out.iter().rev() {
            text.replace_range(std::ops::Range::<usize>::from(*range), TAKEN_OUT);
        }
        // Clear of the last line, which the diff may have changed.
        text.push_str("\n\n\n");
        let mut open: Option<&str> = None;
        for ((within, _), (_, item)) in &self.items {
            if within.as_deref() != open {
                if open.is_some() {
                    text.push_str("}\n");
                }
                if let Some(name) = within {
                    text.push_str(&format!("mod {name} {{\n"));
                }
                open = within.as_deref();
            }
            text.push_str(item);
            text.push('\n');
        }
        if open.is_some() {
            text.push_str("}\n");
        }
        Some(text)
    }
}

/// The text of the constant, function or struct `name` at the top of `file`,
/// and the other names of the file it uses. `None` when it uses a name that
/// may be something else.
fn item_named(file: &ast::SourceFile, name: &str) -> Option<(String, Vec<String>)> {
    let item = file.items().find_map(|item| {
        let (of, item) = match item {
            ast::Item::Const(item) => (item.name(), item.syntax().clone()),
            ast::Item::Fn(item) => (item.name(), item.syntax().clone()),
            ast::Item::Struct(item) => (item.name(), item.syntax().clone()),
            ast::Item::Enum(item) => (item.name(), item.syntax().clone()),
            _ => return None,
        };
        of.is_some_and(|of| of.text() == name).then_some(item)
    })?;
    let root = file.syntax();
    if path_of(&item, name, root).as_deref() != Some(name) || !has_one_meaning(root, name) {
        return None;
    }
    let bound: BTreeSet<String> = item
        .descendants()
        .filter_map(ast::Name::cast)
        .map(|name| name.text().to_string())
        .collect();
    let mut needs = Vec::new();
    for token in item
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
    {
        let parent = token.parent()?;
        let in_macro = parent
            .ancestors()
            .any(|node| ast::TokenTree::can_cast(node.kind()));
        let in_attribute = parent
            .ancestors()
            .any(|node| ast::Attr::can_cast(node.kind()));
        if in_attribute {
            continue;
        }
        if in_macro && token.kind() == SyntaxKind::STRING {
            // `"{LIMIT}"` reads a name too.
            if token
                .text()
                .replace("{{", "")
                .split('{')
                .skip(1)
                .any(|hole| {
                    let read: String = hole
                        .chars()
                        .take_while(|c| c.is_alphanumeric() || *c == '_')
                        .collect();
                    !read.is_empty()
                        && !read.starts_with(|c: char| c.is_ascii_digit())
                        && !bound.contains(&read)
                })
            {
                return None;
            }
            continue;
        }
        if matches!(token.text(), "crate" | "self" | "super" | "Self") {
            return None;
        }
        if token.kind() != SyntaxKind::IDENT || !(in_macro || starts_a_path(&token)) {
            continue;
        }
        let text = token.text();
        if bound.contains(text) {
            continue;
        }
        if STD_NAMES.contains(&text) {
            if declares_or_imports(root, text) {
                return None;
            }
            continue;
        }
        // A macro of the file may spell anything.
        if in_macro || matches!(text, "format" | "vec") {
            let of_std = matches!(text, "format" | "vec") && !declares_or_imports(root, text);
            if of_std {
                continue;
            }
            return None;
        }
        needs.push(text.to_string());
    }
    Some((item.text().to_string(), needs))
}

/// Whether the name is the first of a path, and no field or method.
fn starts_a_path(token: &SyntaxToken) -> bool {
    token
        .parent()
        .and_then(|name| name.parent())
        .and_then(ast::PathSegment::cast)
        .is_some_and(|segment| segment.parent_path().qualifier().is_none())
}

/// Every path `text` spells: `n`, `K` and `limits::K` in `n * K + limits::K`.
fn paths_in(text: &str) -> Vec<Vec<&str>> {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut paths: Vec<Vec<&str>> = Vec::new();
    let mut end_of_last = None;
    let mut rest = 0;
    while let Some(start) = text
        .get(rest..)
        .and_then(|left| left.find(word))
        .map(|at| at + rest)
    {
        let end = text
            .get(start..)
            .and_then(|left| left.find(|c| !word(c)))
            .map_or(text.len(), |at| at + start);
        if let Some(name) = text.get(start..end) {
            let joined = end_of_last
                .and_then(|last| text.get(last..start))
                .is_some_and(|between| between == "::");
            match paths.last_mut().filter(|_| joined) {
                Some(path) => path.push(name),
                None => paths.push(vec![name]),
            }
        }
        end_of_last = Some(end);
        rest = end;
    }
    paths
}
