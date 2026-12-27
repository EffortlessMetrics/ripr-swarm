//! Under which names the files of the workspace give a test the owner: its own
//! name, another name (`export const h = f`, `export { f as h }`), or a
//! declaration that calls it (`export const g = (n) => f(n) + 1`), callers of
//! callers included.

use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use super::super::super::related_tests::{
    ImporterAliasMap, caller_text_memoized, importer_alias_map,
};

use super::{
    Path, PathBuf, TsAliasMap, TypeScriptOwner, first_word, identifier_offsets,
    in_declared_pattern, is_ident_byte, module_stems, normalized_path,
    ts_mask_literals_and_comments,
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
    /// How an import names the file, without its ending; its path; and every
    /// directory above it, with a slash at the end.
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
    known: Rc<CallerText>,
}

/// What a text says whichever function is asked about. One run keeps it: a
/// large diff asks every file again for each function it changes.
pub(crate) struct CallerText {
    loads: Vec<Load>,
    code: OnceCell<String>,
    words: OnceCell<HashSet<String>>,
}

/// A line that names a path or a package.
struct Load {
    stems: BTreeSet<String>,
    /// The local names of the default export or the whole module, `default`
    /// where it has none.
    whole: Vec<String>,
    /// `export * from "./m"`.
    passes_all: bool,
    /// `utils` in `export * as utils from "./m"`, `default` in
    /// `export default require("./m")`.
    passes_as: Option<String>,
}

impl Load {
    fn is_of(&self, stems: &[String]) -> bool {
        stems.iter().any(|stem| self.stems.contains(stem.as_str()))
    }
}

impl<'a> Text<'a> {
    fn new(path: &Path, raw: &'a str, packages: &LocalPackages<'_>) -> Self {
        let mut hasher = DefaultHasher::new();
        raw.hash(&mut hasher);
        let key = (packages.digest(), path.to_path_buf(), hasher.finish());
        let known = caller_text_memoized(&key, || {
            Rc::new(CallerText {
                loads: Self::read_loads(path, raw, packages),
                code: OnceCell::new(),
                words: OnceCell::new(),
            })
        });
        Self { raw, known }
    }

    fn read_loads(path: &Path, raw: &str, packages: &LocalPackages<'_>) -> Vec<Load> {
        let mut loads = Vec::new();
        // Where the statement of the line may have begun: `import h, {`.
        let mut open: Option<&str> = None;
        let mut above = "";
        for line in raw.lines() {
            let start = line.trim_start();
            let binds = ["import ", "export ", "const ", "let ", "var "]
                .iter()
                .any(|keyword| start.starts_with(keyword));
            if binds {
                open = Some(start);
            }
            let mut stems = loaded_stems(line);
            stems.extend(packages.loaded_by(path, line));
            if !stems.is_empty() {
                let head = if binds || start.starts_with('}') || above.ends_with('=') {
                    open
                } else {
                    None
                };
                loads.push(read_load(stems, head));
            }
            above = line.trim_end();
        }
        loads
    }

    fn code(&self) -> &str {
        self.known
            .code
            .get_or_init(|| ts_mask_literals_and_comments(self.raw))
    }

    /// The identifiers of the code, and the words that are a whole string:
    /// `m["f"]`.
    fn words(&self) -> &HashSet<String> {
        self.known.words.get_or_init(|| {
            let code = identifiers(self.code()).map(String::from);
            code.chain(quoted_words(self.raw).map(String::from))
                .collect()
        })
    }

    fn loads_of<'t>(&'t self, stems: &'t [String]) -> impl Iterator<Item = &'t Load> {
        self.known.loads.iter().filter(|load| load.is_of(stems))
    }

    /// The local names under which it uses the default export, or the whole
    /// module, of a file with one of `stems`. Empty when it only takes named
    /// exports from it.
    fn whole_module_names(&self, stems: &[String]) -> Vec<String> {
        let mut names: Vec<String> = self
            .loads_of(stems)
            .flat_map(|load| load.whole.iter().cloned())
            .collect();
        if !identifier_offsets(self.code(), "default").is_empty() {
            names.push("default".to_string());
            names.extend(renamed(self.code(), "default"));
        }
        names
    }
}

/// `head` is the first line of the statement, when it binds or exports.
fn read_load(stems: BTreeSet<String>, head: Option<&str>) -> Load {
    let mut load = Load {
        stems,
        whole: Vec::new(),
        passes_all: false,
        passes_as: None,
    };
    let Some((keyword, bound)) = head.and_then(|head| head.split_once(' ')) else {
        // `(await import("./g")).default(5)` binds no name.
        load.whole.push("default".to_string());
        return load;
    };
    let mut bound = bound.trim_start();
    if keyword == "export" {
        if let Some(rest) = bound.strip_prefix('*') {
            load.passes_as = rest.trim_start().strip_prefix("as ").and_then(first_word);
            load.passes_all = load.passes_as.is_none();
            return load;
        }
        let Some(rest) = ["const ", "let ", "var "]
            .iter()
            .find_map(|keyword| bound.strip_prefix(keyword))
        else {
            // `export function g() { return import("./m").then(..) }`.
            if bound.starts_with("default ") {
                load.passes_as = Some("default".to_string());
            }
            if !bound.starts_with('{') {
                load.whole.push("default".to_string());
            }
            return load;
        };
        bound = rest.trim_start();
    }
    let bound = bound
        .strip_prefix('*')
        .and_then(|rest| rest.trim_start().strip_prefix("as "))
        .unwrap_or(bound);
    load.whole
        .extend(first_word(bound).filter(|_| !bound.starts_with('{')));
    load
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
            .map(|(path, text)| (path, Text::new(path, text, &packages)))
            .collect();
        loaders.sort_unstable_by_key(|(path, _)| *path);
        let mut takers: HashMap<&str, Vec<usize>> = HashMap::new();
        for (at, (_, text)) in loaders.iter().enumerate() {
            for stem in text.known.loads.iter().flat_map(|load| &load.stems) {
                takers.entry(stem).or_default().push(at);
            }
        }
        // The owner's module stands first, then every loader in order.
        let mut files: Vec<HandedFile> = vec![HandedFile {
            stems: names_of_file(&owner.file),
            ..HandedFile::default()
        }];
        files.extend(loaders.iter().map(|(path, _)| HandedFile {
            stems: names_of_file(path),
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
            for at in by_path {
                if at + 1 == gain.at {
                    continue;
                }
                reads += 1;
                if reads > MOST_READS {
                    return None;
                }
                let (_, text) = loaders.get(at)?;
                let file = files.get_mut(at + 1)?;
                let before = (file.by_default, file.unread);
                let whole = text.whole_module_names(&stems);
                let mut taken: Vec<String> = gain
                    .names
                    .iter()
                    .filter(|name| !file.names.contains(*name) && text.words().contains(*name))
                    .cloned()
                    .collect();
                if by_default {
                    // `export { default } from "./g"`.
                    file.by_default |= whole.iter().any(|name| name == "default");
                    taken.extend(whole.iter().filter(|name| *name != "default").cloned());
                }
                file.unread |= unread;
                if !gain.names.is_empty() {
                    let passed = whole
                        .iter()
                        .filter(|name| *name != "default" && is_passed_on(text.code(), name));
                    taken.extend(passed.cloned());
                    taken.extend(
                        text.loads_of(&stems)
                            .filter_map(|load| load.passes_as.clone()),
                    );
                }
                let mut names = file.take_names(text.code(), taken, &whole);
                if text.loads_of(&stems).any(|load| load.passes_all) {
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
    pub(super) fn given_to(&self, path: &Path, text: &str) -> Given {
        let text = Text::new(path, text, &self.packages);
        let loaded: BTreeSet<usize> = text
            .known
            .loads
            .iter()
            .flat_map(|load| &load.stems)
            .filter_map(|stem| self.by_stem.get(stem))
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
                    .filter(|word| file.names.contains(*word) && !is_only_a_key(&text, word))
                    .cloned(),
            );
            if file.by_default {
                names.extend(text.whole_module_names(&file.stems));
            }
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

    /// `other.f(1)` is not the owner; `m.f(1)` and `exports.f` are. A file
    /// that holds the whole module may have given it another name.
    fn is_other_member(&self, code: &str, at: usize, modules: &[String]) -> bool {
        let before = code.get(..at).unwrap_or_default().trim_end();
        let Some(receiver) = before.strip_suffix('.') else {
            return false;
        };
        let start = receiver
            .rfind(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
            .map_or(0, |at| at + 1);
        let word = receiver.get(start..).unwrap_or_default();
        modules.is_empty()
            && !word.is_empty()
            && !matches!(word, "exports" | "this" | "globalThis")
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
        if ["function", "class", "const", "let", "var", "typeof"]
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

/// The name of a whole module stands on its own somewhere past its import:
/// `export { math }`, `run(math)`.
fn is_passed_on(code: &str, module: &str) -> bool {
    identifier_offsets(code, module).into_iter().any(|at| {
        let before = code.get(..at).unwrap_or_default().trim_end();
        let after = code.get(at + module.len()..).unwrap_or_default();
        let after = after.trim_start();
        let binds = ["import", " as", "const", "let", "var", "typeof", "."];
        (before.ends_with("...") || !binds.iter().any(|word| before.ends_with(word)))
            && !["from ", ".", "?."]
                .iter()
                .any(|next| after.starts_with(next))
    })
}

/// Every use of `name` in the code is the key of an object: `{ f: 1 }`.
fn is_only_a_key(text: &Text<'_>, name: &str) -> bool {
    let code = text.code();
    let uses = identifier_offsets(code, name);
    !uses.is_empty()
        && !quoted_words(text.raw).any(|word| word == name)
        && uses.iter().all(|&at| {
            let before = code.get(..at).unwrap_or_default().trim_end();
            let after = code.get(at + name.len()..).unwrap_or_default();
            after.trim_start().starts_with(':')
                && before.ends_with(['{', ','])
                && !in_declared_pattern(before)
        })
}

fn names_of_file(path: &Path) -> Vec<String> {
    let mut names = module_stems(path);
    let path = normalized_path(path);
    names.push("/".to_string());
    names.extend(
        path.match_indices('/')
            .filter_map(|(end, _)| path.get(..=end))
            .map(String::from),
    );
    names.push(path);
    names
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
            if by_default {
                return Around::Declared {
                    names: Vec::new(),
                    by_default,
                };
            }
            // `export { f }`, `export * from`.
            return if head.starts_with("export") {
                Around::Nothing
            } else {
                Around::Unnamed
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
            // `default: return g(n);` in a switch renames nothing.
            first_word(local).filter(|word| !matches!(word.as_str(), "return" | "throw"))
        })
        .collect()
}

fn identifiers(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
        .filter(|word| !word.is_empty())
}

/// The words that fill a whole string literal, where code can hold one. An
/// apostrophe of a comment mostly follows a word.
fn quoted_words(text: &str) -> impl Iterator<Item = &str> {
    let mut before = "";
    text.split(QUOTES).filter(move |part| {
        let opens = before
            .trim_end()
            .ends_with(['[', '(', ',', '|', '=', ':', '?']);
        before = part;
        opens && !part.is_empty() && part.len() < 80 && part.bytes().all(is_ident_byte)
    })
}

/// The aliases that apply, and the name they are asked for.
type KnownName = (Option<(u64, u64)>, String);

/// The packages of this workspace, and the path aliases of its configuration.
struct LocalPackages<'a> {
    alias_map: Option<&'a TsAliasMap>,
    /// Most files load the same few packages.
    known: RefCell<HashMap<KnownName, Option<String>>>,
}

impl LocalPackages<'_> {
    fn digest(&self) -> Option<(u64, u64)> {
        self.alias_map.map(TsAliasMap::cache_digest)
    }

    /// The files and directories of this workspace that `line` of `file`
    /// loads by the name of a package or an alias.
    fn loaded_by(&self, file: &Path, line: &str) -> impl Iterator<Item = String> {
        let mut found = Vec::new();
        if let Some(alias_map) = self.alias_map
            && ["from", "import", "require"]
                .iter()
                .any(|word| line.contains(word))
        {
            let quoted = line.split(QUOTES).skip(1).step_by(2);
            let paths = quoted.filter(|path| {
                !path.is_empty() && path.len() < 200 && !path.starts_with(['.', '/'])
            });
            found.extend(paths.filter_map(|path| self.resolve(alias_map, file, path)));
        }
        found.into_iter()
    }

    fn resolve(&self, alias_map: &TsAliasMap, file: &Path, name: &str) -> Option<String> {
        // The nearest configuration that has aliases decides them.
        let nearest = importer_alias_map(alias_map, alias_map.root(), file);
        let aliases = match &nearest {
            ImporterAliasMap::Root => Some(alias_map),
            ImporterAliasMap::Nested(nested) => Some(nested.as_ref()),
            ImporterAliasMap::NestedUnavailable(_) => None,
        };
        if name.starts_with('#') && !aliases.is_some_and(|map| map.paths_key_matches(name)) {
            // The package of the importer decides.
            let target = alias_map.resolve_subpath_import(file, name);
            return Some(target.map_or("/".to_string(), |target| normalized_path(&target)));
        }
        let key = (aliases.map(TsAliasMap::cache_digest), name.to_string());
        if let Some(known) = self.known.borrow().get(&key) {
            return known.clone();
        }
        let target = aliases
            .and_then(|map| map.resolve(name))
            .map(|file| normalized_path(&file));
        // A package whose entry is a build may hand on any of its files.
        let target = target.or_else(|| {
            let directory = alias_map.workspace_package_dir_for(name)?;
            Some(format!("{}/", normalized_path(directory)))
        });
        self.known.borrow_mut().insert(key, target.clone());
        target
    }
}

fn is_source_name(part: &str) -> bool {
    part.rsplit_once('.').is_some_and(|(_, ending)| {
        ["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"].contains(&ending)
    })
}

/// The string that opens at `quote` is what an import or a mock names.
fn is_loaded_at(line: &str, quote: usize) -> bool {
    let before = line.get(..quote).unwrap_or_default().trim_end();
    ["from", "import", "import(", "mock("]
        .iter()
        .any(|word| before.ends_with(word))
        || before.contains("require(")
}

/// The last part of every path that `text` quotes, with and without what
/// follows each dot. A bare word is a
/// path only where one is loaded: `import { g } from "g"`; `g.ts` always is. A type import runs nothing.
fn loaded_stems(text: &str) -> BTreeSet<String> {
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
        let mut in_path = false;
        for (at, found) in line.match_indices(['\'', '"', '`', '/']) {
            if let Some(part) = start.and_then(|start| line.get(start..at))
                && found.starts_with(QUOTES)
                && !part.is_empty()
                && (in_path
                    || part.starts_with('.')
                    || is_loaded_at(line, at - part.len() - 1)
                    || is_source_name(part))
            {
                stems.insert(part.to_string());
                stems.extend(
                    part.match_indices('.')
                        .filter_map(|(dot, _)| part.get(..dot))
                        .filter(|stem| !stem.is_empty())
                        .map(String::from),
                );
            }
            start = Some(at + 1);
            in_path = found == "/";
        }
    }
    stems
}
