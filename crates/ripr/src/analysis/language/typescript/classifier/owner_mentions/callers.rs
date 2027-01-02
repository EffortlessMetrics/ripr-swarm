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

use super::whole_module::{
    MemberCall, calls_of_helper, calls_of_members, namespace_names, runs_members_unnamed,
};
use super::{
    Path, PathBuf, TsAliasMap, TypeScriptOwner, code_with_ascii_spaces, first_word,
    identifier_offsets, import_spans, in_declared_pattern, is_ident_byte, module_stems,
    normalized_path,
};

const QUOTES: [char; 3] = ['\'', '"', '`'];

/// How far behind `require(` its path may stand. A bundle is one long line.
const MOST_ARGUMENT: usize = 200;

/// How many times a file may be read again because one it loads gained a
/// name. Past it the search has no answer.
const MOST_READS: usize = 8192;

/// What the uses in one file may cost before the file counts as unread.
const MOST_BYTES_GONE_OVER: usize = 32 * 1024 * 1024;

/// What a text can use of the files that hand the owner on.
pub(super) enum Given {
    /// It loads a file that uses the owner in a way this reader cannot name.
    Unread,
    Uses {
        names: BTreeSet<String>,
        /// What it calls without the name (`lib[key](5)`), here with the
        /// owner's name where only the owner is given.
        calls: Vec<MemberCall>,
    },
}

pub(super) struct HandedOn<'a> {
    files: Vec<HandedFile>,
    by_stem: HashMap<String, Vec<usize>>,
    places: HashSet<String>,
    only_compute: bool,
    requires: bool,
    packages: LocalPackages<'a>,
}

#[derive(Default)]
struct HandedFile {
    /// How an import names the file, without its ending; its path; and every
    /// directory above it, with a slash at the end.
    stems: Vec<String>,
    names: HashSet<String>,
    /// Exported objects that hold every function of a module under its own
    /// name (`Object.assign(toolkit, compat)`), `default` included.
    objects: BTreeSet<String>,
    /// `export default f`, `module.exports = f`.
    by_default: bool,
    /// A module-level statement such as `app.get("/", () => f(1))`.
    unread: bool,
    /// Bytes gone over for the uses in this file.
    gone_over: usize,
}

/// One source text and what this reader asks of it, each worked out once.
struct Text<'a> {
    raw: &'a str,
    /// The places of every file of the workspace (`place_of_file`).
    places: &'a HashSet<String>,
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
    /// The files it loads by a relative path.
    relative: Vec<Relative>,
    /// The local names of the default export or the whole module, `default`
    /// where it has none.
    whole: Vec<String>,
    /// `export * from "./m"`.
    passes_all: bool,
    /// `utils` in `export * as utils from "./m"`, `default` in
    /// `export default require("./m")`.
    passes_as: Option<String>,
}

/// `"../orders/service"`, which names one file however many others share the
/// last part of its path.
struct Relative {
    /// `./src/orders/service`, seen from the root of the workspace.
    places: Vec<String>,
    /// Its last part, for a path that leads to no file that was read.
    stems: BTreeSet<String>,
}

impl Load {
    /// What may stand for a loaded file in `HandedFile::stems`.
    fn keys<'t>(&'t self, places: &'t HashSet<String>) -> impl Iterator<Item = &'t String> {
        let relative = self.relative.iter().flat_map(move |load| {
            let is_known = load.places.iter().any(|place| places.contains(place));
            let exact = load.places.iter().filter(move |_| is_known);
            exact.chain(load.stems.iter().filter(move |_| !is_known))
        });
        self.stems.iter().chain(relative)
    }
}

impl<'a> Text<'a> {
    fn new(
        path: &Path,
        raw: &'a str,
        packages: &LocalPackages<'_>,
        places: &'a HashSet<String>,
    ) -> Self {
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
        Self { raw, places, known }
    }

    fn read_loads(path: &Path, raw: &str, packages: &LocalPackages<'_>) -> Vec<Load> {
        let mut loads = Vec::new();
        // Where the statement of the line may have begun: `import h, {`.
        let mut open: Option<&str> = None;
        let mut above = "";
        for line in raw.lines() {
            let start = line.trim_start();
            if start.starts_with("//") || start.starts_with("* ") && !line.starts_with('*') {
                // `* toPath("..a")` in a comment.
                continue;
            }
            let binds = ["import ", "export ", "const ", "let ", "var "]
                .iter()
                .any(|keyword| start.starts_with(keyword));
            if binds {
                open = Some(start);
            }
            let head = if binds || start.starts_with('}') || above.ends_with('=') {
                open
            } else {
                None
            };
            above = line.trim_end();
            // A type import runs nothing, by whatever path.
            let is_type =
                |text: &str| text.starts_with("import type ") || text.starts_with("export type ");
            if is_type(start) || start.starts_with("} from") && open.is_some_and(is_type) {
                continue;
            }
            let (mut stems, relative) = loaded_by_path(path, line);
            stems.extend(packages.loaded_by(path, line));
            if !stems.is_empty() || !relative.is_empty() {
                let mut load = read_load(stems, head);
                load.relative = relative;
                loads.push(load);
            }
        }
        loads
    }

    fn code(&self) -> &str {
        self.known
            .code
            .get_or_init(|| code_with_ascii_spaces(self.raw))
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

    /// Whether it does nothing with the value of `names` that can fail: it
    /// calls no other function, reads no member or index, takes no value
    /// apart, and throws nothing. Loads and `exports.g =` do not count. What
    /// only looks like one of these, such as `n > (m)`, says no as well.
    fn only_computes(&self, names: &HashSet<String>) -> bool {
        let code = self.code();
        let word_before = |at: usize| {
            let before = code.get(..at).unwrap_or_default().trim_end();
            (before, last_word(before))
        };
        let fails = ["throw", "new", "in", "instanceof"];
        !identifiers(code).any(|word| fails.contains(&word))
            && !["</", "/>", "`"].iter().any(|text| code.contains(text))
            && code.match_indices(['(', '[', '.', '}']).all(|(at, found)| {
                let after = code.get(at + 1..).unwrap_or_default().trim_start();
                let (before, word) = word_before(at);
                match found {
                    // Brackets that group, or the parameters of a generic
                    // declaration. `h<T>(..)` and `h!(..)` call.
                    "(" if word.is_empty() => {
                        before.is_empty()
                            || before.ends_with("=>")
                            || declares_generic(before)
                            || before.strip_suffix('!').is_some_and(|before| {
                                before
                                    .trim_end()
                                    .ends_with(['(', ',', ';', '{', '=', '&', '|', '?', ':', '!'])
                                    || before.trim_end().ends_with("=>")
                                    || before.trim_end().ends_with("return")
                            })
                            || before.ends_with([
                                '(', ',', ';', '{', '=', ':', '?', '&', '|', '+', '-', '*', '/',
                                '%',
                            ])
                    }
                    "(" => {
                        names.contains(word)
                            || matches!(word, "function" | "async" | "return" | "if")
                            // `require("./data/" + f(1))` may find no file.
                            || word == "require"
                                && after.split_once(')').is_some_and(|(path, _)| {
                                    identifiers(path).next().is_none() && !path.contains('(')
                                })
                    }
                    // `number[]`
                    "[" => after.starts_with(']'),
                    "." => {
                        matches!(word, "module" | "exports")
                            || word.starts_with(|c: char| c.is_ascii_digit())
                    }
                    // `const { a } = f(1)` fails on a missing value, and
                    // so does `const { a }: T = f(1)`.
                    _ if after.starts_with(':') => false,
                    _ => after
                        .strip_prefix('=')
                        .is_none_or(|value| value.trim_start().starts_with("require(")),
                }
            })
    }

    fn loads_of<'t>(&'t self, stems: &'t [String]) -> impl Iterator<Item = &'t Load> {
        self.known
            .loads
            .iter()
            .filter(|load| load.keys(self.places).any(|key| stems.contains(key)))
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
        relative: Vec::new(),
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
        let places: HashSet<String> = sources
            .keys()
            .chain([&owner.file])
            .flat_map(|path| places_of_file(path))
            .collect();
        let mut loaders: Vec<(&PathBuf, Text<'_>)> = sources
            .iter()
            .filter(|(path, _)| {
                **path == owner.file || !super::super::super::discovery::is_test_file(path)
            })
            .map(|(path, text)| (path, Text::new(path, text, &packages, &places)))
            .collect();
        loaders.sort_unstable_by_key(|(path, _)| *path);
        let mut takers: HashMap<&str, Vec<usize>> = HashMap::new();
        for (at, (_, text)) in loaders.iter().enumerate() {
            for stem in text.known.loads.iter().flat_map(|load| load.keys(&places)) {
                takers.entry(stem).or_default().push(at);
            }
        }
        let mut files: Vec<HandedFile> = loaders
            .iter()
            .map(|(path, _)| HandedFile {
                stems: names_of_file(path),
                ..HandedFile::default()
            })
            .collect();
        let own_at = loaders
            .iter()
            .position(|(path, _)| **path == owner.file)
            .unwrap_or(files.len());
        if own_at == files.len() {
            // Its text was not read, so it loads nothing here.
            files.push(HandedFile {
                stems: names_of_file(&owner.file),
                ..HandedFile::default()
            });
        }
        let module = files.get_mut(own_at)?;
        let own = vec![owner.name.clone()];
        let gained = match sources.get(&owner.file) {
            Some(text) => module.take_names(&code_with_ascii_spaces(text), own, &[]),
            None => {
                module.names.extend(own.iter().cloned());
                own
            }
        };
        // The files that gained something and have not yet handed it on. A
        // barrel that waits collects what each of its modules gains.
        let mut open = VecDeque::from([own_at]);
        // What a component file hands on is not known, to any module above it.
        let mut above: Vec<usize> = (0..loaders.len())
            .filter(|&at| {
                loaders
                    .get(at)
                    .is_some_and(|(_, text)| super::loads_a_component(text.raw))
            })
            .collect();
        while let Some(at) = above.pop() {
            let file = files.get_mut(at)?;
            if file.unread {
                continue;
            }
            file.unread = true;
            let stems = file.stems.iter();
            above.extend(
                stems
                    .filter_map(|stem| takers.get(stem.as_str()))
                    .flatten()
                    .copied(),
            );
        }
        let mut waiting: HashMap<usize, Vec<String>> = HashMap::from([(own_at, gained)]);
        let mut reads = 0usize;
        while let Some(from) = open.pop_front() {
            let gained = waiting.remove(&from)?;
            let given = files.get(from)?;
            let (stems, by_default, unread) = (given.stems.clone(), given.by_default, given.unread);
            let objects = given.objects.clone();
            let by_path: BTreeSet<usize> = stems
                .iter()
                .filter_map(|stem| takers.get(stem.as_str()))
                .flatten()
                .copied()
                .collect();
            for at in by_path {
                if at == from {
                    continue;
                }
                reads += 1;
                if reads > MOST_READS {
                    return None;
                }
                let (_, text) = loaders.get(at)?;
                let file = files.get_mut(at)?;
                let before = (file.by_default, file.unread);
                let whole = text.whole_module_names(&stems);
                let mut taken: Vec<String> = gained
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
                let mut copied_names: Vec<String> = Vec::new();
                if !gained.is_empty() {
                    let is_import = |name: &&String| *name != "default";
                    let mut whole: Vec<&String> = whole.iter().filter(is_import).collect();
                    let held = objects.iter().filter(is_import);
                    let known = whole.len();
                    whole.extend(held.filter(|name| text.words().contains(*name)));
                    let (code, is_object) = (text.code(), whole.len() > known);
                    let passed = whole.iter().any(|name| is_passed_on(code, name));
                    if is_object || passed || objects.contains("default") {
                        match copied_objects(code, &whole) {
                            Some(copied) => {
                                let copies = !copied.is_empty();
                                file.objects.extend(copied);
                                if copies {
                                    copied_names.extend(gained.iter().cloned());
                                }
                            }
                            None => {
                                let passed = whole.iter().filter(|name| is_passed_on(code, name));
                                taken.extend(passed.map(|name| (*name).clone()));
                            }
                        }
                    }
                    taken.extend(
                        text.loads_of(&stems)
                            .filter_map(|load| load.passes_as.clone()),
                    );
                }
                let mut names = file.take_names(text.code(), taken, &whole);
                if text.loads_of(&stems).any(|load| load.passes_all) {
                    for name in &gained {
                        if file.names.insert(name.clone()) {
                            names.push(name.clone());
                        }
                    }
                }
                for name in copied_names {
                    if file.names.insert(name.clone()) {
                        names.push(name);
                    }
                }
                if !names.is_empty() || before != (file.by_default, file.unread) {
                    waiting
                        .entry(at)
                        .or_insert_with(|| {
                            open.push_back(at);
                            Vec::new()
                        })
                        .extend(names);
                }
            }
        }
        let mut holders = files
            .iter()
            .enumerate()
            .filter(|(_, file)| !file.names.is_empty())
            .map(|(at, file)| (loaders.get(at).map(|(_, text)| text), file));
        // A file whose text was not read may do anything.
        let only_compute = holders
            .clone()
            .all(|(text, file)| text.is_some_and(|text| text.only_computes(&file.names)));
        let requires =
            holders.any(|(text, _)| text.is_none_or(|text| text.words().contains("require")));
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
            places,
            only_compute,
            requires,
            packages,
        })
    }

    /// Whether no file that holds the owner or a caller can fail on what the
    /// owner returns, so that running it alone notices nothing.
    pub(super) fn callers_only_compute(&self) -> bool {
        self.only_compute
    }

    /// Whether one of those files loads another by `require`.
    pub(super) fn a_caller_requires(&self) -> bool {
        self.requires
    }

    /// Whether `text`, which loads a file nobody read, such as a build, can
    /// run the owner there: it names the owner or a caller, or goes through
    /// all that the module holds.
    pub(super) fn may_name_a_user(&self, path: &Path, text: &str) -> bool {
        let text = Text::new(path, text, &self.packages, &self.places);
        let names_one = |file: &HandedFile| {
            let mut names = file.names.iter().chain(&file.objects);
            // What an unread file declares may be anything.
            !file.unread && names.any(|name| text.words().contains(name))
        };
        self.files.iter().any(names_one) || {
            let whole = namespace_names(text.code());
            let any = calls_any_member(text.code(), &[]);
            calls_any_member(text.code(), &whole)
                || (any || runs_members_unnamed(text.code(), &whole)) && {
                    let found = calls_of_members(path, text.raw, &whole, None);
                    any && found.unread || !found.calls.is_empty()
                }
        }
    }

    /// Every name in `text` that a file it loads gives it.
    pub(super) fn given_to(
        &self,
        path: &Path,
        text: &str,
        sources: &HashMap<PathBuf, String>,
    ) -> Given {
        let text = Text::new(path, text, &self.packages, &self.places);
        let loaded: BTreeSet<usize> = text
            .known
            .loads
            .iter()
            .flat_map(|load| load.keys(&self.places))
            .filter_map(|stem| self.by_stem.get(stem))
            .flatten()
            .copied()
            .collect();
        let mut names = BTreeSet::new();
        let mut calls = Vec::new();
        for file in loaded.iter().filter_map(|&at| self.files.get(at)) {
            if file.unread {
                return Given::Unread;
            }
            if !file.names.is_empty() {
                let whole = text.whole_module_names(&file.stems);
                if !whole.is_empty() && calls_any_member(text.code(), &[]) {
                    let imported = namespace_names(text.code());
                    if calls_any_member(text.code(), &imported)
                        || calls_of_members(path, text.raw, &imported, None).unread
                    {
                        return Given::Unread;
                    }
                }
                if !whole.is_empty() && runs_members_unnamed(text.code(), &whole) {
                    calls.extend(file.called_unnamed(path, text.raw, &whole, sources));
                }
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
        Given::Uses { names, calls }
    }
}

impl HandedFile {
    /// The calls that the test file `path` makes of what this file holds
    /// without naming it. `whole` are its names for this file.
    fn called_unnamed(
        &self,
        path: &Path,
        text: &str,
        whole: &[String],
        sources: &HashMap<PathBuf, String>,
    ) -> Vec<MemberCall> {
        // A loop over all runs the only function that matters here.
        let only = match self.names.len() {
            1 => self.names.iter().next().map(String::as_str),
            _ => None,
        };
        let found = calls_of_members(path, text, whole, only);
        let mut calls = found.calls;
        for helper in &found.helpers {
            let file = sources
                .iter()
                .find(|(file, _)| leads_to(path, &helper.module, file));
            if let Some((file, text)) = file {
                calls.extend(calls_of_helper(file, text, helper, only));
            }
        }
        calls.retain(|call| {
            call.name
                .as_ref()
                .is_none_or(|name| self.names.contains(name))
        });
        if let Some(only) = only {
            for call in &mut calls {
                call.name = Some(only.to_string());
            }
        }
        calls
    }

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
                // Each use reads its declaration from the top, so a table of
                // thousands of callers is not followed.
                self.gone_over = self.gone_over.saturating_add(code.len());
                if self.gone_over > MOST_BYTES_GONE_OVER {
                    self.unread = true;
                    return gained;
                }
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
        let word = last_word(receiver);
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
            // `export default async function f() {`
            let head = before
                .strip_suffix("function")
                .or_else(|| before.strip_suffix("class"));
            if let Some(head) = head.map(str::trim_end) {
                let head = head.strip_suffix("async").unwrap_or(head).trim_end();
                self.by_default |= head.ends_with("export default");
            }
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

/// `code` goes through the members of a loaded module, so it can call one
/// without its name: `Object.values(m)`, or `m[name](1)` beside
/// `Object.keys(m)`. The parser reads the uses of the `imported` modules
/// (`import * as m from ".."`), so they do not count here.
fn calls_any_member(code: &str, imported: &[String]) -> bool {
    let is_loaded = |module: &str| {
        let module = module.trim_start_matches("await ").trim_start();
        module.starts_with("import(")
            || module.starts_with("require(")
            || first_word(module).is_some_and(|module| {
                !imported.contains(&module)
                    && identifier_offsets(code, &module).into_iter().any(|at| {
                        let after = code.get(at + module.len()..).unwrap_or_default();
                        let after = after.trim_start();
                        let statement = after.split([';', '\n']).next().unwrap_or_default();
                        after.starts_with("from ")
                            || after.starts_with('=')
                                && ["import(", "require("]
                                    .iter()
                                    .any(|load| statement.contains(load))
                    })
            })
    };
    let lists = |calls: &[&str]| {
        calls.iter().any(|call| {
            code.match_indices(call).any(|(at, _)| {
                is_loaded(code.get(at + call.len()..).unwrap_or_default().trim_start())
            })
        })
    };
    lists(&["Object.values(", "Object.entries("])
        || lists(&["Object.keys(", " in "])
            && code.match_indices("](").any(|(at, _)| {
                let before = code.get(..at).unwrap_or_default();
                before
                    .rsplit_once('[')
                    .is_some_and(|(module, _)| is_loaded(last_word(module)))
            })
}

/// The objects that `code` exports and that hold every function of the
/// `modules` under its own name, so a test that runs one names it:
/// `Object.assign(toolkit, compat)`, then `export { toolkit as default }`.
/// `None` when a module, or such an object, goes anywhere else.
fn copied_objects(code: &str, modules: &[&String]) -> Option<BTreeSet<String>> {
    let imports = import_spans(code);
    let mut exported = BTreeSet::new();
    let mut known: BTreeSet<String> = BTreeSet::new();
    let mut open: Vec<String> = modules.iter().map(|name| (*name).clone()).collect();
    while let Some(name) = open.pop() {
        if !known.insert(name.clone()) {
            continue;
        }
        for at in identifier_offsets(code, &name) {
            let before = code.get(..at)?.trim_end();
            let after = code.get(at + name.len()..)?.trim_start();
            let binds = ["function", "class", "const", "let", "var", "typeof"];
            if imports
                .iter()
                .any(|(start, end)| (*start..*end).contains(&at))
                || binds.iter().any(|word| before.ends_with(word))
                || after.starts_with('.')
                || after.starts_with("?.")
            {
                continue;
            }
            let start = before.rfind([';', '}', '\n']).map_or(0, |at| at + 1);
            let head = before.get(start..)?.trim_start();
            let ends = after.starts_with([';', '\n']) || after.is_empty();
            if head == "Object.assign(" {
                // The target: `Object.assign(toolkit, compat);`.
                continue;
            }
            if let Some(target) = head
                .strip_prefix("Object.assign(")
                .and_then(|target| target.strip_suffix(','))
            {
                let target = target.trim();
                let is_name = first_word(target).is_some_and(|word| word == target);
                if !is_name || !after.starts_with(')') {
                    return None;
                }
                open.push(target.to_string());
            } else if let Some(place) = head.strip_suffix('=') {
                // `toolkit.bind.placeholder = toolkit;` adds no function.
                let root = first_word(place)?;
                if !ends || !place.contains('.') || root != name {
                    return None;
                }
            } else if head == "export default" && ends {
                exported.insert("default".to_string());
            } else if is_in_export_list(before) {
                exported.insert(match after.strip_prefix("as ") {
                    Some(alias) => first_word(alias)?,
                    None => name.clone(),
                });
            } else {
                return None;
            }
        }
        if ["const", "let", "var"].iter().any(|keyword| {
            code.contains(&format!("export {keyword} {name} "))
                || code.contains(&format!("export {keyword} {name}:"))
        }) {
            exported.insert(name);
        }
    }
    Some(exported)
}

/// `before` ends inside the braces of `export { a, b }`.
fn is_in_export_list(before: &str) -> bool {
    before.rfind('{').is_some_and(|open| {
        let list = before.get(open + 1..).unwrap_or_default();
        !list.contains(['}', '(', ':'])
            && before
                .get(..open)
                .is_some_and(|head| head.trim_end().ends_with("export"))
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

/// `./src/orders/service`, and for an index file also its directory. The dot
/// keeps it apart from a name that is no path.
fn places_of_file(path: &Path) -> Vec<String> {
    let path = normalized_path(path);
    let bare = without_source_ending(&path);
    let mut places = vec![format!("./{bare}")];
    if let Some(directory) = bare.strip_suffix("index")
        && (directory.is_empty() || directory.ends_with('/'))
    {
        places.push(format!("./{}", directory.trim_end_matches('/')));
    }
    places
}

fn without_source_ending(path: &str) -> &str {
    let bare = path.rsplit_once('.').map_or(path, |(bare, _)| bare);
    if is_source_name(path) { bare } else { path }
}

/// Whether the relative path `target` names `module` in `file`.
pub(super) fn leads_to(file: &Path, target: &str, module: &Path) -> bool {
    let own = places_of_file(module);
    target.starts_with('.')
        && places_of_relative(file, target)
            .iter()
            .any(|place| own.contains(place))
}

/// The places that the relative path `target` may name in `file`: with its
/// ending taken for one (`./g.js`) and for a part of the name (`./g.service`).
/// Empty when it leaves the workspace or is only worked out as it runs.
fn places_of_relative(file: &Path, target: &str) -> Vec<String> {
    let file = normalized_path(file);
    let mut parts: Vec<&str> = file.split('/').collect();
    parts.pop();
    if target.contains(['$', '?', '#', '\\']) || file.starts_with('/') {
        return Vec::new();
    }
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return Vec::new();
                }
            }
            _ => parts.push(part),
        }
    }
    let whole = format!("./{}", parts.join("/"));
    let bare = without_source_ending(&whole).to_string();
    let mut places = vec![whole];
    if places.first() != Some(&bare) {
        places.push(bare);
    }
    places
}

fn names_of_file(path: &Path) -> Vec<String> {
    let mut names = module_stems(path);
    names.extend(places_of_file(path));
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
    let code = code_with_ascii_spaces(source);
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
            // `export = f`, `export = { g: (n) => f(n) }`.
            if head.starts_with("export") && words.trim_start().starts_with('=') {
                return exported_object(words).unwrap_or(Around::Declared {
                    names: Vec::new(),
                    by_default: true,
                });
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
                    // `module.exports = { g: (n) => f(n) }` also gives `g`.
                    None => exported_object(rest).unwrap_or_else(|| declared(Vec::new(), true)),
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

/// For `= { a, g: (n) => ` before a use, the member it stands in: `g`.
/// `Around::Unnamed` where the literal is wrapped (`Object.freeze({ g: .. })`,
/// `exports = { g: .. }`) or the member has no plain name. `None` when no
/// object literal is assigned.
fn exported_object(assigned: &str) -> Option<Around> {
    let literal = assigned.trim_start().strip_prefix('=')?;
    let wrapper = first_word(literal).unwrap_or_default();
    let wrapped = literal
        .trim_start()
        .get(wrapper.len()..)
        .unwrap_or_default();
    let wrapped = wrapped.trim_start();
    if !matches!(
        wrapper.as_str(),
        "" | "function" | "class" | "async" | "new"
    ) && wrapped.starts_with(['.', '(', '='])
        && !wrapped.starts_with("=>")
        && wrapped.contains('{')
    {
        return Some(Around::Unnamed);
    }
    let inside = literal.trim_start().strip_prefix('{')?;
    let mut depth = 0usize;
    let mut start = 0;
    for (at, found) in inside.match_indices(['(', ')', '[', ']', '{', '}', ',']) {
        match found {
            "(" | "[" | "{" => depth += 1,
            "," if depth == 0 => start = at + 1,
            "," => {}
            // The literal ended before the use.
            _ if depth == 0 => return None,
            _ => depth -= 1,
        }
    }
    let mut member = inside.get(start..).unwrap_or_default().trim_start();
    for modifier in ["async ", "get ", "set "] {
        member = member.strip_prefix(modifier).unwrap_or(member).trim_start();
    }
    let member = member.trim_start_matches('*');
    // `{ f }` gives the use its own name, and `{ ...f }` none.
    let names = if member.is_empty() || member.starts_with("...") {
        Vec::new()
    } else {
        match first_word(member) {
            Some(name) => vec![name],
            // `[key]: f`
            None => return Some(Around::Unnamed),
        }
    };
    Some(Around::Declared {
        names,
        by_default: true,
    })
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
        let is_import = |c: char| c.is_ascii_alphanumeric() || "#/@._-~".contains(c);
        if name.starts_with('#') && !name.chars().all(is_import) {
            return None;
        }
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

/// The identifier that `text` ends in, empty when it ends in something else.
pub(super) fn last_word(text: &str) -> &str {
    let start = text
        .char_indices()
        .rfind(|(_, c)| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
        .map_or(0, |(at, c)| at + c.len_utf8());
    text.get(start..).unwrap_or_default()
}

/// `before` ends in `function g<T, U>`.
fn declares_generic(before: &str) -> bool {
    before.ends_with('>')
        && before.rsplit_once("function ").is_some_and(|(_, named)| {
            first_word(named)
                .and_then(|name| named.trim_start().get(name.len()..))
                .is_some_and(|types| types.starts_with('<') && !types.contains(['(', ';', '{']))
        })
}

fn is_source_name(part: &str) -> bool {
    part.rsplit_once('.').is_some_and(|(_, ending)| {
        ["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"].contains(&ending)
    })
}

/// The string that opens at `quote` is what an import or a mock names.
fn is_loaded_at(line: &str, quote: usize) -> bool {
    let before = line.get(..quote).unwrap_or_default().trim_end();
    ["from", "import", "import(", "mock(", "Actual(", "resolve("]
        .iter()
        .any(|word| before.ends_with(word))
        || before
            .rsplit_once("require(")
            .is_some_and(|(_, argument)| argument.len() < MOST_ARGUMENT)
}

/// The dots at `quote` are a text, not a directory: `"..."`, `s.split(".")`,
/// `c === "."`. One that is given a name may be loaded later.
fn is_plain_dot(line: &str, part: &str, quote: usize) -> bool {
    let before = line.get(..quote).unwrap_or_default().trim_end();
    let is_named = before.ends_with('=')
        && ["const ", "let ", "var ", "export "]
            .iter()
            .any(|keyword| line.trim_start().starts_with(keyword));
    let is_dots = part.bytes().all(|byte| byte == b'.');
    is_dots && (part.len() > 2 || !is_loaded_at(line, quote) && !is_named)
}

/// The last part of every path that `text` quotes, with and without what
/// follows each dot. A bare word is a
/// path only where one is loaded: `import { g } from "g"`; `g.ts` always is.
/// A relative path that is loaded comes apart from those, with the places it
/// leads to from `file`.
fn loaded_by_path(file: &Path, text: &str) -> (BTreeSet<String>, Vec<Relative>) {
    let mut stems = BTreeSet::new();
    let mut relative = Vec::new();
    for line in text.lines() {
        let mut opened = None;
        let mut start = None;
        let mut in_path = false;
        for (at, found) in line.match_indices(['\'', '"', '`', '/']) {
            let mut part = start.and_then(|start| line.get(start..at));
            if part == Some("") && in_path && found.starts_with(QUOTES) {
                // `from "../lib/"` names the directory.
                part = opened
                    .and_then(|quote| line.get(quote + 1..at))
                    .and_then(|path| path.trim_end_matches('/').rsplit('/').next());
            }
            if let Some(part) = part
                && found.starts_with(QUOTES)
                && !part.is_empty()
                && !is_plain_dot(line, part, opened.unwrap_or(at))
                && (in_path
                    || part.starts_with('.')
                    || is_loaded_at(line, at - part.len() - 1)
                    || is_source_name(part))
            {
                let mut last = BTreeSet::from([part.to_string()]);
                last.extend(
                    part.match_indices('.')
                        .filter_map(|(dot, _)| part.get(..dot))
                        .filter(|stem| stem.bytes().any(|byte| byte != b'.'))
                        .map(String::from),
                );
                let is_loaded = opened.is_some_and(|quote| is_loaded_at(line, quote));
                let path = opened.and_then(|quote| line.get(quote + 1..at));
                let is_relative = path.is_some_and(|path| path.starts_with('.'));
                if (!is_loaded || is_relative) && last.remove("index") {
                    // `"dist/index.js"` names one directory's, and
                    // `name !== "index.mjs"` none in particular.
                    let directory = path.and_then(|path| path.rsplit('/').nth(1));
                    let named = directory.filter(|name| !name.bytes().all(|byte| byte == b'.'));
                    last.extend(named.map(String::from));
                }
                let places = opened
                    .filter(|_| is_loaded)
                    .and_then(|quote| line.get(quote + 1..at))
                    .filter(|path| {
                        matches!(*path, "." | "..")
                            || path.starts_with("./")
                            || path.starts_with("../")
                    })
                    .map_or_else(Vec::new, |path| places_of_relative(file, path));
                if places.is_empty() {
                    stems.extend(last);
                } else {
                    relative.push(Relative {
                        places,
                        stems: last,
                    });
                }
            }
            if found.starts_with(QUOTES) {
                opened = Some(at);
            }
            start = Some(at + 1);
            in_path = found == "/";
        }
    }
    (stems, relative)
}
