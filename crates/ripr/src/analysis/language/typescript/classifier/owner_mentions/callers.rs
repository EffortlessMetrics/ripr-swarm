//! Under which names the files of the workspace give a test the owner: its own
//! name, another name (`export const h = f`, `export { f as h }`), or a
//! declaration that calls it (`export const g = (n) => f(n) + 1`), callers of
//! callers included.

use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

use super::{
    PathBuf, TsAliasMap, TypeScriptOwner, first_word, identifier_offsets, in_declared_pattern,
    is_ident_byte, module_stems, ts_mask_literals_and_comments,
};

const QUOTES: [char; 3] = ['\'', '"', '`'];

/// How many times a file may be read again because one it loads gained a
/// name. Past it the search has no answer.
const MOST_READS: usize = 8192;

/// What a text can use of the files that hand the owner on.
pub(super) enum Given {
    Names(BTreeSet<String>),
    /// It loads a file that uses the owner in a way this reader cannot name.
    Unread,
}

pub(super) struct HandedOn<'a> {
    files: Vec<HandedFile>,
    by_stem: HashMap<String, Vec<usize>>,
    packages: LocalPackages<'a>,
}

#[derive(Default)]
struct HandedFile {
    /// How an import names the file, without its ending.
    stems: Vec<String>,
    names: HashSet<String>,
    /// `export default f`, `module.exports = f`.
    by_default: bool,
    /// A module-level statement such as `app.get("/", () => f(1))`.
    unread: bool,
}

/// What one file gained and has not yet handed on.
struct Gain {
    at: usize,
    names: Vec<String>,
}

/// One source text and what this reader asks of it, each worked out once.
struct Text<'a> {
    raw: &'a str,
    loads: BTreeSet<&'a str>,
    /// It takes names from a package of this workspace.
    takes_from_package: bool,
    code: OnceCell<String>,
    words: OnceCell<HashSet<String>>,
}

impl<'a> Text<'a> {
    fn new(raw: &'a str, packages: &LocalPackages<'_>) -> Self {
        let loads = loaded_stems(raw);
        Self {
            raw,
            loads,
            takes_from_package: packages.are_loaded_by(raw),
            code: OnceCell::new(),
            words: OnceCell::new(),
        }
    }

    fn code(&self) -> &str {
        self.code
            .get_or_init(|| ts_mask_literals_and_comments(self.raw))
    }

    /// The identifiers of the code, and the words that are a whole string:
    /// `m["f"]`.
    fn words(&self) -> &HashSet<String> {
        self.words.get_or_init(|| {
            let code = identifiers(self.code()).map(String::from);
            code.chain(quoted_words(self.raw).map(String::from))
                .collect()
        })
    }

    /// The local names under which it uses the default export, or the whole
    /// module, of a file with one of `stems`. Empty when it only takes named
    /// exports from it.
    fn whole_module_names(&self, stems: &[String]) -> Vec<String> {
        let mut names = Vec::new();
        for line in self.raw.lines() {
            let loads = loaded_stems(line);
            if !stems.iter().any(|stem| loads.contains(stem.as_str())) {
                continue;
            }
            let line = line.trim_start();
            let Some(bound) = ["import ", "const ", "let ", "var "]
                .iter()
                .find_map(|keyword| line.strip_prefix(keyword))
            else {
                // `(await import("./g")).default(5)` binds no name.
                if !line.starts_with('}') {
                    names.push("default".to_string());
                }
                continue;
            };
            let bound = bound.trim_start();
            let bound = bound
                .strip_prefix('*')
                .and_then(|rest| rest.trim_start().strip_prefix("as "))
                .unwrap_or(bound);
            names.extend(first_word(bound).filter(|_| !bound.starts_with('{')));
        }
        if self.words().contains("default") {
            names.push("default".to_string());
            names.extend(renamed(self.code(), "default"));
        }
        names
    }
}

impl<'a> HandedOn<'a> {
    /// `None` when the callers are too many to follow.
    pub(super) fn read(
        owner: &TypeScriptOwner,
        sources: &HashMap<PathBuf, String>,
        alias_map: Option<&'a TsAliasMap>,
    ) -> Option<Self> {
        let packages = LocalPackages {
            alias_map,
            known: RefCell::default(),
        };
        let mut loaders: Vec<(&PathBuf, Text<'_>)> = sources
            .iter()
            .filter(|(path, _)| {
                **path != owner.file && !super::super::super::discovery::is_test_file(path)
            })
            .map(|(path, text)| (path, Text::new(text, &packages)))
            .collect();
        loaders.sort_unstable_by_key(|(path, _)| *path);
        let mut takers: HashMap<&str, Vec<usize>> = HashMap::new();
        for (at, (_, text)) in loaders.iter().enumerate() {
            for &stem in &text.loads {
                takers.entry(stem).or_default().push(at);
            }
        }
        let package_takers: Vec<usize> = loaders
            .iter()
            .enumerate()
            .filter_map(|(at, (_, text))| text.takes_from_package.then_some(at))
            .collect();

        // The owner's module stands first, then every loader in order.
        let mut files: Vec<HandedFile> = vec![HandedFile {
            stems: module_stems(&owner.file),
            ..HandedFile::default()
        }];
        files.extend(loaders.iter().map(|(path, _)| HandedFile {
            stems: module_stems(path),
            ..HandedFile::default()
        }));
        let module = files.first_mut()?;
        let own = vec![owner.name.clone()];
        let gained = match sources.get(&owner.file) {
            Some(text) => module.take_names(&ts_mask_literals_and_comments(text), own, &[]),
            None => {
                module.names.extend(own.iter().cloned());
                own
            }
        };
        let mut open = VecDeque::from([Gain {
            at: 0,
            names: gained,
        }]);
        let mut reads = 0usize;
        while let Some(gain) = open.pop_front() {
            let given = files.get(gain.at)?;
            let (stems, by_default, unread) = (given.stems.clone(), given.by_default, given.unread);
            let by_path: BTreeSet<usize> = stems
                .iter()
                .filter_map(|stem| takers.get(stem.as_str()))
                .flatten()
                .copied()
                .collect();
            for &at in by_path.iter().chain(&package_takers) {
                if at + 1 == gain.at {
                    continue;
                }
                reads += 1;
                if reads > MOST_READS {
                    return None;
                }
                let (_, text) = loaders.get(at)?;
                let is_loaded = by_path.contains(&at);
                let file = files.get_mut(at + 1)?;
                let before = (file.by_default, file.unread);
                let whole = if is_loaded {
                    text.whole_module_names(&stems)
                } else {
                    Vec::new()
                };
                let mut taken: Vec<String> = gain
                    .names
                    .iter()
                    .filter(|name| !file.names.contains(*name) && text.words().contains(*name))
                    .cloned()
                    .collect();
                if is_loaded && by_default {
                    // `export { default } from "./g"`.
                    file.by_default |= whole.iter().any(|name| name == "default");
                    taken.extend(whole.iter().filter(|name| *name != "default").cloned());
                }
                file.unread |= is_loaded && unread;
                let mut names = file.take_names(text.code(), taken, &whole);
                if is_loaded && text.raw.contains("export *") {
                    for name in &gain.names {
                        if file.names.insert(name.clone()) {
                            names.push(name.clone());
                        }
                    }
                }
                if !names.is_empty() || before != (file.by_default, file.unread) {
                    open.push_back(Gain { at: at + 1, names });
                }
            }
        }
        let mut by_stem: HashMap<String, Vec<usize>> = HashMap::new();
        for (at, file) in files.iter().enumerate() {
            if !file.names.is_empty() || file.by_default || file.unread {
                for stem in &file.stems {
                    by_stem.entry(stem.clone()).or_default().push(at);
                }
            }
        }
        Some(Self {
            files,
            by_stem,
            packages,
        })
    }

    /// Every name in `text` that a file it loads gives it.
    pub(super) fn given_to(&self, text: &str) -> Given {
        let text = Text::new(text, &self.packages);
        let loaded: BTreeSet<usize> = text
            .loads
            .iter()
            .filter_map(|stem| self.by_stem.get(*stem))
            .flatten()
            .copied()
            .collect();
        let mut names = BTreeSet::new();
        for file in loaded.iter().filter_map(|&at| self.files.get(at)) {
            if file.unread {
                return Given::Unread;
            }
            names.extend(
                text.words()
                    .iter()
                    .filter(|word| file.names.contains(*word))
                    .cloned(),
            );
            if file.by_default {
                names.extend(text.whole_module_names(&file.stems));
            }
        }
        if text.takes_from_package {
            names.extend(
                text.words()
                    .iter()
                    .filter(|word| self.files.iter().any(|file| file.names.contains(*word)))
                    .cloned(),
            );
        }
        let other: Vec<String> = names
            .iter()
            .flat_map(|name| renamed(text.code(), name))
            .collect();
        names.extend(other);
        Given::Names(names)
    }
}

impl HandedFile {
    /// Adds `taken`, the names `code` binds to one of them, and the
    /// declarations that use one. Returns the names that are new. `modules`
    /// are its names for a whole module.
    fn take_names(&mut self, code: &str, taken: Vec<String>, modules: &[String]) -> Vec<String> {
        let mut gained = Vec::new();
        let mut open = taken;
        while let Some(name) = open.pop() {
            if name == "default" {
                self.by_default = true;
                continue;
            }
            let uses = identifier_offsets(code, &name);
            let is_other = |at: &usize| self.is_other_member(code, *at, modules);
            if self.names.contains(&name) || (!uses.is_empty() && uses.iter().all(is_other)) {
                continue;
            }
            self.names.insert(name.clone());
            for at in uses {
                self.take_use(code, at, &name, modules, &mut open);
            }
            gained.push(name);
        }
        gained
    }

    /// `other.f(1)` is not the owner; `m.f(1)` and `exports.f` are.
    fn is_other_member(&self, code: &str, at: usize, modules: &[String]) -> bool {
        let before = code.get(..at).unwrap_or_default().trim_end();
        let Some(receiver) = before.strip_suffix('.') else {
            return false;
        };
        let start = receiver
            .rfind(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
            .map_or(0, |at| at + 1);
        let word = receiver.get(start..).unwrap_or_default();
        !word.is_empty()
            && !matches!(word, "exports" | "this" | "globalThis")
            && !modules.iter().any(|module| module == word)
            && !self.names.contains(word)
    }

    fn take_use(
        &mut self,
        code: &str,
        at: usize,
        name: &str,
        modules: &[String],
        found: &mut Vec<String>,
    ) {
        let (Some(before), Some(after)) = (code.get(..at), code.get(at + name.len()..)) else {
            return;
        };
        let (before, after) = (before.trim_end(), after.trim_start());
        if let Some(alias) = after.strip_prefix("as ") {
            found.extend(first_word(alias));
            return;
        }
        if before.ends_with("export default") {
            self.by_default = true;
            return;
        }
        if before.ends_with(['{', ',']) && in_declared_pattern(before) {
            // `const { f: h } = m` binds `h`, `const { f } = m` nothing new.
            found.extend(after.strip_prefix(':').and_then(first_word));
            return;
        }
        if ["function", "const", "let", "var", "typeof"]
            .iter()
            .any(|keyword| before.ends_with(keyword))
        {
            return;
        }
        if self.is_other_member(code, at, modules) {
            return;
        }
        match declaration_around(code, at) {
            Around::Nothing => {}
            Around::Declared { names, by_default } => {
                self.by_default |= by_default;
                found.extend(names);
            }
            Around::Unnamed => self.unread = true,
        }
    }
}

/// The names other than its own under which `source` hands `owner` on.
pub(super) fn names_in_module(owner: &TypeScriptOwner, source: &str) -> Vec<String> {
    let mut module = HandedFile::default();
    let code = ts_mask_literals_and_comments(source);
    let mut names = module.take_names(&code, vec![owner.name.clone()], &[]);
    names.retain(|name| *name != owner.name);
    names.sort_unstable();
    names
}

/// The module-level statement around a use of the owner.
enum Around {
    /// An import, an export list, a type, or a line that only prints.
    Nothing,
    Declared {
        names: Vec<String>,
        by_default: bool,
    },
    /// A statement that declares no name this reader can give.
    Unnamed,
}

/// Reads the last line above `at` that starts at the margin with something
/// other than a closing bracket.
fn declaration_around(code: &str, at: usize) -> Around {
    let mut start = code
        .get(..at)
        .and_then(|before| before.rfind('\n'))
        .map_or(0, |end| end + 1);
    loop {
        let line = code.get(start..).unwrap_or_default();
        if !line.starts_with([' ', '\t', '\r', '\n', '}', ')', ']', '{']) {
            break;
        }
        if start == 0 {
            return Around::Unnamed;
        }
        start = code
            .get(..start - 1)
            .and_then(|before| before.rfind('\n'))
            .map_or(0, |end| end + 1);
    }
    let head = code.get(start..at).unwrap_or_default();
    if head.starts_with("console.") {
        return Around::Nothing;
    }
    let mut words = head;
    let mut by_default = false;
    loop {
        let Some(word) = first_word(words) else {
            return if by_default || !head.starts_with("export") {
                if by_default {
                    Around::Declared {
                        names: Vec::new(),
                        by_default,
                    }
                } else {
                    Around::Unnamed
                }
            } else {
                // `export { f }`, `export * from`.
                Around::Nothing
            };
        };
        let rest = words.trim_start().get(word.len()..).unwrap_or_default();
        let declared = |names: Vec<String>, by_default: bool| {
            if names.is_empty() && !by_default {
                Around::Unnamed
            } else {
                Around::Declared { names, by_default }
            }
        };
        match word.as_str() {
            "export" | "async" | "declare" | "abstract" => words = rest,
            "default" => {
                by_default = true;
                words = rest;
            }
            "import" | "type" | "interface" => return Around::Nothing,
            "const" | "let" | "var" if !rest.trim_start().starts_with("enum") => {
                return declared(declared_names(rest), by_default);
            }
            "const" => words = rest,
            "function" | "class" | "enum" | "namespace" => {
                let rest = rest.trim_start().trim_start_matches('*');
                return declared(first_word(rest).into_iter().collect(), by_default);
            }
            "exports" => {
                let name = rest.strip_prefix('.').and_then(first_word);
                return declared(name.into_iter().collect(), by_default);
            }
            "module" if rest.trim_start().starts_with(".exports") => {
                let rest = rest.trim_start().trim_start_matches(".exports");
                return match rest.strip_prefix('.').and_then(first_word) {
                    Some(name) => declared(vec![name], by_default),
                    None => declared(Vec::new(), true),
                };
            }
            // `impl = (n) => f(n)`.
            _ if rest.trim_start().starts_with('=') && !rest.trim_start().starts_with("==") => {
                return declared(vec![word], by_default);
            }
            _ => {
                return if by_default {
                    declared(Vec::new(), true)
                } else {
                    Around::Unnamed
                };
            }
        }
    }
}

/// The names that `a = 1, { b, c: d } = ..` declares, every one of them.
fn declared_names(declarators: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    let ends = declarators
        .match_indices(['(', ')', '[', ']', '{', '}', ','])
        .chain([(declarators.len(), ",")]);
    for (at, found) in ends {
        match found {
            "(" | "[" | "{" => depth += 1,
            "," if depth == 0 => {
                let one = declarators.get(start..at).unwrap_or_default().trim_start();
                if one.starts_with(['{', '[']) {
                    let end = one.find(['}', ']']).unwrap_or(one.len());
                    names.extend(identifiers(one.get(..end).unwrap_or_default()).map(String::from));
                } else {
                    names.extend(first_word(one));
                }
                start = at + 1;
            }
            "," => {}
            _ => depth = depth.saturating_sub(1),
        }
    }
    if depth > 0 {
        // The use stands inside the brackets of the last one.
        let one = declarators.get(start..).unwrap_or_default().trim_start();
        if one.starts_with(['{', '[']) {
            let end = one.find(['}', ']']).unwrap_or(one.len());
            names.extend(identifiers(one.get(..end).unwrap_or_default()).map(String::from));
        } else {
            names.extend(first_word(one));
        }
    }
    names
}

/// The local names that `code` gives `name`: `name as h`, `{ name: h }`.
fn renamed(code: &str, name: &str) -> Vec<String> {
    identifier_offsets(code, name)
        .into_iter()
        .filter_map(|at| {
            let after = code.get(at + name.len()..)?.trim_start();
            let local = after
                .strip_prefix("as ")
                .or_else(|| after.strip_prefix(':'))?;
            first_word(local)
        })
        .collect()
}

fn identifiers(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
        .filter(|word| !word.is_empty())
}

/// The words that fill a whole string literal.
fn quoted_words(text: &str) -> impl Iterator<Item = &str> {
    text.split(QUOTES)
        .filter(|part| !part.is_empty() && part.len() < 80 && part.bytes().all(is_ident_byte))
}

/// The packages of this workspace, and the path aliases of its configuration.
struct LocalPackages<'a> {
    alias_map: Option<&'a TsAliasMap>,
    /// Most files load the same few packages.
    known: RefCell<HashMap<String, bool>>,
}

impl LocalPackages<'_> {
    fn are_loaded_by(&self, text: &str) -> bool {
        let Some(alias_map) = self.alias_map else {
            return false;
        };
        ["from", "import", "require"].iter().any(|word| {
            text.match_indices(word).any(|(at, _)| {
                let rest = text.get(at + word.len()..).unwrap_or_default();
                let path = rest
                    .trim_start_matches([' ', '('])
                    .strip_prefix(QUOTES)
                    .and_then(|rest| rest.split(QUOTES).next());
                path.is_some_and(|path| {
                    !path.is_empty()
                        && path.len() < 200
                        && !path.starts_with(['.', '/'])
                        && self.is_local(alias_map, path)
                })
            })
        })
    }

    fn is_local(&self, alias_map: &TsAliasMap, path: &str) -> bool {
        if let Some(&known) = self.known.borrow().get(path) {
            return known;
        }
        let local = path.starts_with('#')
            || alias_map.workspace_package_dir_for(path).is_some()
            || alias_map.resolve(path).is_some();
        self.known.borrow_mut().insert(path.to_string(), local);
        local
    }
}

/// The last part of every path that `text` quotes, with and without what
/// follows each dot. A type import runs nothing.
fn loaded_stems(text: &str) -> BTreeSet<&str> {
    let mut stems = BTreeSet::new();
    for line in text.lines() {
        let trimmed = line.trim_start();
        if ["import type ", "export type "]
            .iter()
            .any(|start| trimmed.starts_with(start))
        {
            continue;
        }
        let mut start = None;
        for (at, found) in line.match_indices(['\'', '"', '`', '/']) {
            if let Some(part) = start.and_then(|start| line.get(start..at))
                && found.starts_with(QUOTES)
                && !part.is_empty()
            {
                stems.insert(part);
                stems.extend(
                    part.match_indices('.')
                        .filter_map(|(dot, _)| part.get(..dot))
                        .filter(|stem| !stem.is_empty()),
                );
            }
            start = Some(at + 1);
        }
    }
    stems
}
