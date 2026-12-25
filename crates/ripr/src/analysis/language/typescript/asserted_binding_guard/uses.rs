//! Every place a test file uses the owner, and whether it is accounted for.
//!
//! An assertion both versions pass says nothing about the rest of the file: a
//! helper (`const chk = (a, b) => expect(fee(a)).toBe(b)`), a hook, or
//! `if (fee(1) !== 5) throw ..` may be the check that notices the edit. A use
//! is accounted for when an assertion ripr judges holds it, when the test
//! drops what it returns, or when a name holds it whose own uses are all
//! accounted for. Every call must also be one the version reader runs to the
//! end on both versions: a call that fails on the new one is noticed.

use super::*;
use crate::analysis::language::typescript::version_run::ResultsAlike;

/// `const want = fee(1)`: the expression, and the names it is written to.
struct Holder {
    at: Range<u32>,
    value: Read,
    names: Vec<String>,
    scope: usize,
    function: bool,
}

/// Where a file uses names, in the order it is written.
#[derive(Default)]
pub(super) struct Uses {
    /// Each name, its scope and its place.
    pub(super) places: Vec<(String, usize, u32)>,
    /// Names that an assignment writes.
    pub(super) targets: HashSet<u32>,
    /// Callees of the calls that stand as a statement.
    pub(super) dropped: HashSet<u32>,
    /// Every call without a spread.
    pub(super) calls: Vec<Read>,
    /// Every member read from a name, outermost first.
    pub(super) members: Vec<(Range<u32>, Read)>,
    /// Members a `delete` removes.
    pub(super) deleted: HashSet<u32>,
    pub(super) big_numbers: bool,
    holders: Vec<Holder>,
}

impl Collector {
    pub(super) fn hold(
        &mut self,
        at: Range<u32>,
        value: Read,
        names: Vec<String>,
        scope: usize,
        function: bool,
    ) {
        self.file.uses.holders.push(Holder {
            at,
            value,
            names,
            scope,
            function,
        });
    }
}

/// The owner calls that both sides of an assertion were made of.
#[derive(Default)]
pub(super) struct Followed {
    calls: HashSet<u32>,
    arguments: BTreeSet<Vec<String>>,
    /// What [`ROW_MARK`] stands for in them.
    pub(super) rows: BTreeSet<String>,
}

impl Followed {
    pub(super) fn add(&mut self, at: u32, arguments: Vec<String>) {
        self.calls.insert(at);
        self.arguments.insert(arguments);
    }
}

/// A test file with a weak assertion.
pub(super) struct JudgedFile {
    pub(super) path: PathBuf,
    source: String,
    pub(super) bindings: Rc<FileBindings>,
    pub(super) names: OwnerNames,
    /// What judged assertions observe, and the expected sides that move with
    /// the edit.
    pub(super) read: Vec<Range<u32>>,
    /// Calls whose arguments are in `arguments`.
    calls: HashSet<u32>,
    /// Written arguments, and whether their results must be the same value.
    arguments: BTreeSet<(Vec<String>, bool)>,
}

impl JudgedFile {
    pub(super) fn read(root: &Path, path: &Path, names: OwnerNames) -> Option<Self> {
        let source = crate::analysis::committed_source::read_source_bytes(root, path)
            .ok()
            .flatten()
            .and_then(super::super::decode_source_bytes)?;
        Some(Self {
            path: path.to_path_buf(),
            bindings: file_bindings(path, &source)?,
            source,
            names,
            read: Vec::new(),
            calls: HashSet::new(),
            arguments: BTreeSet::new(),
        })
    }

    /// The comparison `assertion` was read from. A substituted table row or an
    /// inlined helper reads another expression than the one written there.
    pub(super) fn comparison_of(&self, assertion: &TypeScriptAssertion) -> Option<u32> {
        let written = assertion.observed_expression.as_deref()?.trim();
        let stands_at = |at: u32| {
            self.source
                .get(at as usize..)
                .is_some_and(|text| text.starts_with(written))
        };
        if let Some(start) = assertion.observed_start {
            return stands_at(start).then_some(start);
        }
        // A file rewritten before the tests were read keeps its lines, not
        // its offsets.
        let mut moved = self.on_line(assertion.line).filter(|at| stands_at(*at));
        let only = moved.next()?;
        moved.next().is_none().then_some(only)
    }

    /// The comparisons that start on this 1-based line.
    fn on_line(&self, line: usize) -> impl Iterator<Item = u32> {
        let before = |line: usize| -> usize {
            self.source
                .split_inclusive('\n')
                .take(line)
                .map(str::len)
                .sum()
        };
        let place = before(line.saturating_sub(1))..before(line);
        self.bindings
            .comparisons
            .keys()
            .copied()
            .filter(move |at| place.contains(&(*at as usize)))
    }

    pub(super) fn follow(&mut self, followed: Followed, by_content: bool, work: &Work) {
        self.calls.extend(followed.calls);
        for arguments in followed.arguments {
            if arguments.iter().any(|text| text.contains(ROW_MARK)) {
                let marks: usize = arguments
                    .iter()
                    .map(|text| text.matches(ROW_MARK).count())
                    .sum();
                let length: usize = arguments.iter().map(String::len).sum();
                for row in &followed.rows {
                    // Spent work ends `owner_uses`.
                    if work.spend(length + marks * row.len()).is_none() {
                        return;
                    }
                    let written = arguments.iter().map(|text| text.replace(ROW_MARK, row));
                    self.arguments.insert((written.collect(), !by_content));
                }
            } else {
                self.arguments.insert((arguments, !by_content));
            }
        }
    }

    /// Adds what every assertion of this file that ripr judges observes.
    pub(super) fn add_judged_assertions(&mut self, candidates: &[TypeScriptRelatedCandidate<'_>]) {
        for candidate in candidates {
            let test = candidate.test;
            if test.file != self.path || !candidate.relation.uses_oracle() {
                continue;
            }
            for assertion in &test.assertions {
                let places: Vec<u32> = match self.comparison_of(assertion) {
                    Some(start) => vec![start],
                    None => self.on_line(assertion.line).collect(),
                };
                for start in places {
                    if let Some(compared) = self.bindings.comparisons.get(&start)
                        && compared.in_order
                    {
                        self.read.push(compared.observed_at.clone());
                    }
                }
            }
        }
    }

    /// The text and place of every use of the owner, or `None` when one of
    /// them may notice the edit.
    pub(super) fn owner_uses(
        &self,
        result: &dyn Fn(&[String]) -> Option<ResultsAlike>,
        work: &Work,
    ) -> Option<Vec<(String, usize)>> {
        let uses = &self.bindings.uses;
        let canonical = self.canonical(work);
        let mut arguments = self.arguments.clone();
        let mut known = self.calls.clone();
        for call in &uses.calls {
            let Read::Call(callee, written, at) = call else {
                continue;
            };
            if known.contains(at) || !canonical.is_owner(callee, &Vec::new()) {
                continue;
            }
            let mut texts = Vec::with_capacity(written.len());
            for argument in written {
                let text = canonical.text(argument, &Vec::new(), 0)?;
                (!text.contains([OWNER_MARK, ROW_MARK])).then_some(())?;
                texts.push(text);
            }
            known.insert(*at);
            arguments.insert((texts, false));
        }
        // A name is read once: one unaccounted use anywhere ends the reading.
        let mut open = HashSet::new();
        let mut owner_uses = Vec::new();
        for (name, scope, at) in &uses.places {
            let read = Read::Name(name.clone(), *scope);
            if !canonical.is_owner(&read, &Vec::new()) && !self.names.receivers.contains(name) {
                continue;
            }
            if !known.contains(at) || !self.is_accounted(*at, true, &mut open, work) {
                return None;
            }
            let text = self.source.get(*at as usize..)?;
            let end = text.find('(').unwrap_or(text.len());
            owner_uses.push((text.get(..end)?.to_string(), *at as usize));
        }
        for (arguments, same) in &arguments {
            let alike = result(arguments)?;
            if *same && alike != ResultsAlike::Same {
                return None;
            }
        }
        work.is_left().then_some(owner_uses)
    }

    /// [`Self::owner_uses`] for a changed member of an object. A read of a
    /// member the edit does not reach tells nothing, whoever does it; a write
    /// to one could make the edit show there.
    pub(super) fn object_uses(
        &self,
        siblings: &SiblingMembers,
        line_text: &str,
        work: &Work,
    ) -> Option<Vec<(String, usize)>> {
        let uses = &self.bindings.uses;
        let canonical = self.canonical(work);
        let may_fail = uses.big_numbers
            || !only_returns_plain_operators(line_text)
            || uses
                .places
                .iter()
                .any(|(name, ..)| matches!(name.as_str(), "BigInt" | "Symbol"));
        let mut owner_uses = Vec::new();
        for (name, scope, at) in &uses.places {
            let read = Read::Name(name.clone(), *scope);
            if !canonical.is_owner(&read, &Vec::new()) && !self.names.receivers.contains(name) {
                continue;
            }
            let sibling = uses.members.iter().find(|(place, read)| {
                place.start == *at
                    && canonical
                        .owner_path(read)
                        .is_some_and(|path| siblings.holds(&path))
            });
            let end = match sibling {
                Some(_) if uses.deleted.contains(at) => return None,
                Some((place, _)) => place.end as usize,
                None if may_fail || !self.is_accounted(*at, true, &mut HashSet::new(), work) => {
                    return None;
                }
                None => {
                    let text = self.source.get(*at as usize..)?;
                    *at as usize + text.find('(').unwrap_or(text.len())
                }
            };
            let start = *at as usize;
            owner_uses.push((self.source.get(start..end)?.to_string(), start));
        }
        work.is_left().then_some(owner_uses)
    }

    fn canonical<'f>(&'f self, work: &'f Work) -> Canonical<'f> {
        Canonical {
            file: &self.bindings,
            owner: &self.names,
            followed: RefCell::default(),
            work,
        }
    }

    /// Whether the use at `at` is accounted for; `open` are the holders whose
    /// uses are being read.
    fn is_accounted(
        &self,
        at: u32,
        calls_owner: bool,
        open: &mut HashSet<(String, usize)>,
        work: &Work,
    ) -> bool {
        let uses = &self.bindings.uses;
        if uses.targets.contains(&at) {
            return true;
        }
        let holders = || uses.holders.iter().filter(|holder| holder.at.contains(&at));
        // A helper that does more than return a value may be a check.
        if holders().any(|holder| holder.function && !self.only_computes(&holder.value, work, 0)) {
            return false;
        }
        if self.read.iter().any(|place| place.contains(&at))
            || calls_owner && uses.dropped.contains(&at)
        {
            return true;
        }
        let Some(holder) = holders().min_by_key(|holder| holder.at.end - holder.at.start) else {
            return false;
        };
        self.only_computes(&holder.value, work, 0)
            && holder.names.iter().all(|held| {
                let Some((declared_in, binding)) = self.bindings.resolve(held, holder.scope) else {
                    return false;
                };
                let key = (held.clone(), declared_in);
                if !open.insert(key) {
                    return true;
                }
                // Names that hold names (`const b = a; const c = b;`) nest.
                if work.spend(Work::NAME).is_none() {
                    return false;
                }
                !binding.repeated
                    && uses.places.iter().all(|(used, scope, at)| {
                        used != held
                            || self
                                .bindings
                                .resolve(used, *scope)
                                .is_none_or(|(found, _)| found != declared_in)
                            || self.is_accounted(*at, false, open, work)
                    })
            })
    }

    /// Whether running `read` can do nothing but call the owner and return.
    fn only_computes(&self, read: &Read, work: &Work, depth: usize) -> bool {
        if depth > DEPTH_LIMIT || work.spend(1).is_none() {
            return false;
        }
        let all = |items: &[Read]| {
            items
                .iter()
                .all(|item| self.only_computes(item, work, depth + 1))
        };
        match read {
            Read::Literal(_) | Read::Name(..) => true,
            Read::Built(_, operands) => all(operands),
            Read::Array(items) => all(items),
            Read::Object(properties) => properties
                .iter()
                .all(|(_, value)| self.only_computes(value, work, depth + 1)),
            Read::Member(object, _) | Read::Function(_, object) => {
                self.only_computes(object, work, depth + 1)
            }
            Read::Call(callee, arguments, _) => {
                let canonical = self.canonical(work);
                let is_helper = |callee: Option<Read>| {
                    callee.is_some_and(|callee| {
                        matches!(callee, Read::Function(..))
                            && self.only_computes(&callee, work, depth + 1)
                    })
                };
                let is_map = matches!(callee.as_ref(), Read::Member(list, method)
                    if method == "map" && self.only_computes(list, work, depth + 1));
                (is_map
                    || canonical.is_owner(callee, &Vec::new())
                    || is_helper(canonical.resolved(callee, &Vec::new())))
                    && all(arguments)
            }
            Read::Opaque => false,
        }
    }
}

/// `return a + b + 1;`: the line can neither fail nor make a later one fail.
/// A call, a member, `in` and the like can.
fn only_returns_plain_operators(line_text: &str) -> bool {
    let text = ts_mask_literals_and_comments(line_text);
    let Some(value) = text.trim().strip_prefix("return ") else {
        return false;
    };
    let is_word = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '$');
    let mut before = ' ';
    for c in value.chars() {
        let calls = c == '(' && (is_word(before) || before == ')');
        let reads = c == '.' && !before.is_ascii_digit();
        if calls || reads || !(is_word(c) || c == '.' || " ()+-*/%<>=!&|?:,;'\"".contains(c)) {
            return false;
        }
        if c != ' ' {
            before = c;
        }
    }
    !value.split(|c: char| !is_word(c)).any(|word| {
        matches!(
            word,
            "new" | "throw" | "await" | "yield" | "in" | "instanceof" | "delete" | "import"
        )
    })
}
