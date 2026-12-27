//! From changed lines to conservative exposure facts.

use super::index::{SourceFile, SourceIndex, mentions, slice};
use super::machine::{Alter, Hit, Imports, Machine, Open, Root};
use super::oracle::{Grip, Oracle};
use super::syntax::{Ex, Kind, Span, line_of};
use super::types::Selection;
use super::value::{Num, Val, convert, is_comparison};
use std::collections::{BTreeMap, BTreeSet};

/// One added line, with the line it replaced when the diff pairs them.
pub(super) struct ChangedLine {
    pub(super) line: usize,
    pub(super) before: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Behavior {
    /// An ordered comparison: which side the equal case falls on.
    Boundary,
    /// Any other changed value.
    Value,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Verdict {
    Exposed,
    WeaklyExposed,
    ReachableUnrevealed,
    NoStaticPath,
    InfectionUnknown,
    PropagationUnknown,
    StaticUnknown,
}

/// Why a verdict stops short of a claim; spelled as in RIPR-SPEC-0405.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Limit {
    DispatchUnresolved,
    MacroExpansion,
    OpaqueHelper,
    Syntax,
    /// Operand values depend on code ripr does not compute.
    Values,
    /// Both forms look the same for the inputs ripr could read.
    SameResult,
}

impl Limit {
    /// The spec's token, when it has one for this case.
    pub(super) fn token(self) -> Option<&'static str> {
        match self {
            Limit::DispatchUnresolved => Some("julia_dispatch_set_unresolved"),
            Limit::MacroExpansion => Some("julia_macro_expansion"),
            Limit::OpaqueHelper => Some("opaque_custom_assertion_helper"),
            Limit::Syntax => Some("unsupported_syntax"),
            Limit::Values => Some("activation_boundary_input_unresolved"),
            Limit::SameResult => None,
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Related {
    pub(super) file: String,
    pub(super) line: usize,
    pub(super) testset: String,
    pub(super) assertion: String,
    pub(super) oracle: Option<Oracle>,
    pub(super) direct: bool,
    /// Operand values this call gives the changed comparison.
    pub(super) values: Option<String>,
}

pub(super) struct Report {
    pub(super) file: String,
    pub(super) line: usize,
    pub(super) owner: String,
    /// Where the test that needs an edit is, when one is known.
    pub(super) place: Option<(String, usize, String)>,
    pub(super) behavior: Behavior,
    pub(super) expression: String,
    pub(super) before: Option<String>,
    pub(super) verdict: Verdict,
    pub(super) reach: String,
    pub(super) infect: String,
    pub(super) reveal: String,
    pub(super) related: Vec<Related>,
    /// `lhs == rhs`, only when every readable test misses it.
    pub(super) missing: Option<(String, String)>,
    pub(super) suggestion: Option<String>,
    pub(super) limit: Option<(Limit, String)>,
    pub(super) next_step: String,
    /// Test calls that select another method of the same function.
    pub(super) other_methods: Vec<String>,
    /// A route through other package functions ripr did not follow.
    pub(super) indirect: Option<String>,
}

pub(super) struct Analysis {
    pub(super) reports: Vec<Report>,
    /// Changed lines ripr read but does not model: (path, line, reason).
    pub(super) unmodelled: Vec<(String, usize, String)>,
    pub(super) exhausted: bool,
}

struct Site {
    file: usize,
    span: Span,
    line: usize,
    owner: usize,
    behavior: Behavior,
    before: Option<String>,
}

pub(super) struct Suite {
    pub(super) files: Vec<SourceFile>,
    /// Test files ripr could not read, with their text when it was readable.
    pub(super) unread: Vec<(String, String)>,
}

pub(super) fn analyze(
    index: &SourceIndex,
    suite: &Suite,
    changed: &BTreeMap<String, Vec<ChangedLine>>,
) -> Analysis {
    let mut analysis = Analysis {
        reports: Vec::new(),
        unmodelled: Vec::new(),
        exhausted: false,
    };
    let sites = sites(index, changed, &mut analysis.unmodelled);
    if sites.is_empty() {
        return analysis;
    }
    let imports = imports(index, &suite.files);
    let spans: Vec<(usize, Span)> = sites.iter().map(|s| (s.file, s.span.clone())).collect();
    let relevant: BTreeSet<String> = sites
        .iter()
        .filter_map(|site| index.methods.get(site.owner))
        .flat_map(|owner| index.reaching_names(&owner.name))
        .collect();
    let mut machine = Machine::new(index, &suite.files, &imports, &spans, relevant);
    let entry = suite
        .files
        .iter()
        .position(|f| f.path == "test/runtests.jl" || f.path.ends_with("/test/runtests.jl"));
    machine.run_suite(entry);
    analysis.exhausted = machine.exhausted;
    for (id, site) in sites.iter().enumerate() {
        analysis
            .reports
            .push(report(id, site, index, suite, &machine));
    }
    analysis
}

fn imports(index: &SourceIndex, tests: &[SourceFile]) -> Imports {
    let mut imports = Imports::default();
    imports.modules.insert(index.package.clone());
    for file in tests {
        file.root.walk(&mut |ex| match &*ex.kind {
            Kind::Import(using, module, names, alias) => {
                let root = module
                    .trim_start_matches('.')
                    .split('.')
                    .next()
                    .unwrap_or("");
                if root == index.package {
                    imports.using_package |= *using && names.is_empty();
                    imports.modules.extend(alias.clone());
                    imports.names.extend(
                        names
                            .iter()
                            .map(|(name, alias)| (alias.clone(), name.clone())),
                    );
                }
                imports.test_macros |= matches!(root, "Test" | "ReTest" | "ReTestItems");
            }
            Kind::Macro(name, ..) if name == "testitem" => {
                // A test item gets `using Test` and `using Package` for free.
                imports.test_macros = true;
                imports.using_package = true;
            }
            Kind::Assign(_, target, value) => {
                if let (Some(alias), Some(name)) = (target.name(), value.name())
                    && name == index.package
                {
                    imports.modules.insert(alias.to_string());
                }
            }
            _ => {}
        });
        for line in file.text.lines() {
            if let Some(rest) = line.trim_start().strip_prefix("macro ") {
                let name: String = rest
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                    .collect();
                imports.shadowed_macros.insert(name);
            }
        }
    }
    imports
}

/// Byte range of the edited part of a line, from the replaced line.
fn edited(line: &str, before: Option<&str>, start: usize) -> Span {
    let whole = start..start + line.len();
    let Some(before) = before else { return whole };
    if before == line {
        return whole;
    }
    let same = |(a, b): &(char, char)| a == b;
    let head: usize = line
        .chars()
        .zip(before.chars())
        .take_while(same)
        .map(|(c, _)| c.len_utf8())
        .sum();
    let room = line.len().min(before.len()) - head;
    let mut tail = 0;
    for (a, b) in line.chars().rev().zip(before.chars().rev()) {
        if a != b || tail + a.len_utf8() > room {
            break;
        }
        tail += a.len_utf8();
    }
    start + head..(start + line.len() - tail).max(start + head)
}

fn overlaps(a: &Span, b: &Span) -> bool {
    // An edit that only deletes text is an empty range between its neighbours.
    a.start < b.end && b.start < a.end || (b.is_empty() && a.start <= b.start && b.start <= a.end)
}

fn sites(
    index: &SourceIndex,
    changed: &BTreeMap<String, Vec<ChangedLine>>,
    unmodelled: &mut Vec<(String, usize, String)>,
) -> Vec<Site> {
    let mut out = Vec::new();
    for (id, file) in index.files.iter().enumerate() {
        let Some(lines) = changed.get(&file.path) else {
            continue;
        };
        let mut starts = vec![0usize];
        starts.extend(file.text.match_indices('\n').map(|(at, _)| at + 1));
        for change in lines {
            let Some(start) = change
                .line
                .checked_sub(1)
                .and_then(|l| starts.get(l))
                .copied()
            else {
                continue;
            };
            let line = file
                .text
                .get(start..)
                .and_then(|t| t.lines().next())
                .unwrap_or("");
            let edit = edited(line, change.before.as_deref(), start);
            line_sites(index, id, change, &edit, &mut out, unmodelled);
        }
    }
    out
}

fn line_sites(
    index: &SourceIndex,
    id: usize,
    change: &ChangedLine,
    edit: &Span,
    out: &mut Vec<Site>,
    unmodelled: &mut Vec<(String, usize, String)>,
) {
    let Some(file) = index.files.get(id) else {
        return;
    };
    let mut comparisons: Vec<Span> = Vec::new();
    let mut arithmetic: Vec<Span> = Vec::new();
    let mut statement: Option<Span> = None;
    let mut touched = false;
    let mut type_only: Vec<Span> = Vec::new();
    file.root.walk(&mut |ex| {
        let leaf = matches!(&*ex.kind, Kind::Lit(..) | Kind::Name(_) | Kind::Symbol(_));
        let inside = overlaps(&ex.span, edit);
        let container = matches!(
            &*ex.kind,
            Kind::Block(_)
                | Kind::Module(..)
                | Kind::Def(_)
                | Kind::If(..)
                | Kind::For(..)
                | Kind::While(..)
                | Kind::Struct(..)
                | Kind::Macro(..)
                | Kind::Quote(_)
                | Kind::Other(_)
        );
        touched |= inside && (leaf || !container);
        match &*ex.kind {
            Kind::Binary(op, lhs, rhs) if inside => {
                let operator = lhs.span.end..rhs.span.start;
                let bare = op.trim_start_matches('.');
                if is_comparison(bare) && line_of(&file.text, lhs.span.end) == change.line {
                    comparisons.push(ex.span.clone());
                } else if matches!(
                    bare,
                    "+" | "-" | "*" | "/" | "÷" | "%" | "^" | "&&" | "||" | "==" | "!="
                ) && overlaps(&operator, edit)
                    && line_of(&file.text, lhs.span.end) == change.line
                {
                    arithmetic.push(ex.span.clone());
                }
            }
            Kind::Chain(operands, operators) if inside => {
                for (pair, op) in operands.windows(2).zip(operators) {
                    if let [a, b] = pair
                        && is_comparison(op)
                        && overlaps(&(a.span.start..b.span.end), edit)
                    {
                        comparisons.push(a.span.start..b.span.end);
                    }
                }
            }
            Kind::Block(list) => {
                for item in list.iter().filter(|item| overlaps(&item.span, edit)) {
                    let structural = matches!(
                        &*item.kind,
                        Kind::If(..)
                            | Kind::For(..)
                            | Kind::While(..)
                            | Kind::Def(_)
                            | Kind::Block(_)
                            | Kind::Module(..)
                            | Kind::Struct(..)
                    );
                    if !structural {
                        statement = Some(item.span.clone());
                    }
                }
            }
            Kind::If(header, ..) | Kind::While(header, _) if overlaps(&header.span, edit) => {
                statement = Some(header.span.clone());
            }
            Kind::For(bindings, _) => {
                for (_, iter) in bindings
                    .iter()
                    .filter(|(_, iter)| overlaps(&iter.span, edit))
                {
                    statement = Some(iter.span.clone());
                }
            }
            Kind::Def(def) => {
                if let Some(body) = &def.body
                    && overlaps(&body.span, edit)
                    && !matches!(&*body.kind, Kind::Block(_))
                {
                    statement = Some(body.span.clone());
                }
            }
            Kind::Call(call) => {
                if let Some("zero" | "one" | "typeof" | "eltype") = call.callee.name() {
                    type_only.push(ex.span.clone());
                }
            }
            _ => {}
        }
    });
    if !touched {
        return;
    }
    let within = |outer: &Span, inner: &Span| outer.start <= inner.start && inner.end <= outer.end;
    let hidden = |span: &Span| type_only.iter().any(|outer| within(outer, span));
    let mut chosen: Vec<(Span, Behavior)> = comparisons
        .into_iter()
        .map(|s| (s, Behavior::Boundary))
        .collect();
    if chosen.is_empty() {
        // The innermost edited operator, or the statement when no single
        // operator carries the edit.
        arithmetic.retain(|span| !hidden(span));
        arithmetic.sort_by_key(|span| span.end - span.start);
        let single = arithmetic
            .into_iter()
            .next()
            .filter(|_| change.before.is_some());
        if let Some(span) = single.or(statement) {
            chosen.push((span, Behavior::Value));
        }
    }
    if chosen.is_empty() {
        unmodelled.push((
            file.path.clone(),
            change.line,
            "ripr does not model this kind of change in Julia yet".to_string(),
        ));
    }
    for (span, behavior) in chosen {
        if out.iter().any(|s| s.file == id && s.span == span) {
            continue;
        }
        let Some(owner) = index.owner_at(id, &span) else {
            unmodelled.push((
                file.path.clone(),
                change.line,
                "the change is outside any function, so ripr has no call to follow".to_string(),
            ));
            continue;
        };
        let in_signature = index
            .methods
            .get(owner)
            .is_some_and(|m| within(&m.def.signature, &span) || within(&m.def.signature, edit));
        if in_signature {
            unmodelled.push((
                file.path.clone(),
                change.line,
                "the change alters a method signature, which can change dispatch for every caller"
                    .to_string(),
            ));
            continue;
        }
        out.push(Site {
            file: id,
            span,
            line: change.line,
            owner,
            behavior,
            before: change.before.clone(),
        });
    }
}

/// Finds a node by its span.
fn node_at<'e>(root: &'e Ex, span: &Span) -> Option<&'e Ex> {
    let mut found = None;
    root.walk(&mut |ex| {
        if ex.span == *span {
            found = Some(ex);
        }
    });
    found
}

struct Evidence<'m> {
    /// Hits with their root, root certain and dispatch settled.
    certain: Vec<(&'m Hit, &'m Root)>,
    possible: Vec<&'m Hit>,
    /// Certain calls that enter the owner without reaching the change.
    entered: Vec<&'m Root>,
    /// Certain calls to the same function that select another method.
    elsewhere: Vec<(&'m Root, usize)>,
    /// First unread call or mention of the owner itself.
    open: Option<(String, Limit)>,
    /// First unread route that would reach the owner through other functions.
    indirect: Option<String>,
    mentioned: bool,
}

fn gather<'m>(
    id: usize,
    site: &Site,
    index: &SourceIndex,
    suite: &Suite,
    machine: &'m Machine<'_>,
) -> Evidence<'m> {
    let mut evidence = Evidence {
        certain: Vec::new(),
        possible: Vec::new(),
        entered: Vec::new(),
        elsewhere: Vec::new(),
        open: None,
        indirect: None,
        mentioned: false,
    };
    let Some(owner) = index.methods.get(site.owner) else {
        return evidence;
    };
    for hit in machine.hits.iter().filter(|hit| hit.site == id) {
        match machine.roots.get(hit.root) {
            Some(root) if hit.certain => evidence.certain.push((hit, root)),
            _ => evidence.possible.push(hit),
        }
    }
    let reaching = index.reaching_names(&owner.name);
    for root in &machine.roots {
        if root.entered.get(&site.owner) == Some(&true) {
            evidence.entered.push(root);
        } else if let (Selection::Selected(other), true) = (&root.selection, root.key == owner.key)
        {
            evidence.elsewhere.push((root, *other));
        }
    }
    let leads_here = |method: usize| {
        method == site.owner
            || index.methods.get(method).is_some_and(|m| {
                let mut leads = false;
                m.def.body.iter().for_each(|body| {
                    body.walk(&mut |ex| {
                        mentions(ex, &mut |name| leads |= reaching.contains(name));
                    });
                });
                leads
            })
    };
    let relevant = |open: &&Open| {
        open.names.iter().any(|name| reaching.contains(name))
            && (open.methods.is_empty() || open.methods.iter().any(|m| leads_here(*m)))
    };
    let path = |file: usize| suite.files.get(file).map_or("", |f| f.path.as_str());
    for open in machine.open.iter().filter(relevant) {
        let direct = open.names.contains(&owner.name)
            && (open.methods.is_empty() || open.methods.contains(&site.owner));
        if direct && evidence.open.is_some() || !direct && evidence.indirect.is_some() {
            continue;
        }
        let place = open.file.map_or_else(
            || "package source".to_string(),
            |file| format!("{}:{}", path(file), open.line),
        );
        let names: Vec<&str> = open.names.iter().map(String::as_str).collect();
        let why = format!("`{}` at {place}: {}", names.join("`, `"), open.why);
        if direct {
            evidence.open = Some((why, Limit::DispatchUnresolved));
        } else {
            evidence.indirect = Some(why);
        }
    }
    for (file, source) in suite.files.iter().enumerate() {
        source.root.walk(&mut |ex| {
            let mut found = None;
            mentions(ex, &mut |name| {
                if reaching.contains(name) {
                    found = Some(name.to_string());
                }
            });
            let Some(name) = found else { return };
            evidence.mentioned = true;
            let read = machine.visited.contains(&(file, ex.span.start));
            if !read && name != owner.name {
                evidence.indirect.get_or_insert_with(|| {
                    format!(
                        "`{name}` at {}:{} is used in code ripr does not read",
                        source.path,
                        line_of(&source.text, ex.span.start)
                    )
                });
            } else if !read && evidence.open.is_none() {
                evidence.open = Some((
                    format!(
                        "`{name}` at {}:{} is used in code ripr does not read (a macro, a generated name or an unreached branch)",
                        source.path,
                        line_of(&source.text, ex.span.start)
                    ),
                    Limit::MacroExpansion,
                ));
            }
        });
        if source.damaged
            && evidence.open.is_none()
            && reaching.iter().any(|n| source.text.contains(n.as_str()))
        {
            evidence.open = Some((
                format!("{} did not parse cleanly", source.path),
                Limit::Syntax,
            ));
        }
    }
    for (path, text) in &suite.unread {
        if reaching
            .iter()
            .any(|name| text.is_empty() || text.contains(name.as_str()))
        {
            evidence.mentioned = true;
            evidence
                .open
                .get_or_insert((format!("{path} could not be read"), Limit::Syntax));
        }
    }
    let implicit = |name: &String| {
        index
            .methods_named(&format!("~{name}"))
            .iter()
            .any(|m| index.methods.get(*m).is_some_and(|m| m.called_implicitly()))
    };
    if let Some(name) = reaching
        .iter()
        .find(|name| **name != owner.name && implicit(name))
    {
        evidence.indirect.get_or_insert_with(|| {
            format!("Julia calls `{name}` implicitly, so not every route to this method is visible by name")
        });
    }
    if owner.called_implicitly() {
        evidence.mentioned = true;
        evidence.open.get_or_insert((
            "Julia calls this function implicitly (iteration, indexing, printing, promotion), so its callers are not visible by name".to_string(),
            Limit::DispatchUnresolved,
        ));
    }
    if owner.name.starts_with('(') {
        evidence.open.get_or_insert((
            "this method is called through an object or a type, not by a name ripr can search for"
                .to_string(),
            Limit::DispatchUnresolved,
        ));
    }
    if index.unread_sources || index.files.iter().any(|f| f.damaged) {
        evidence.open.get_or_insert((
            "a package source file did not parse, so another method could be selected".to_string(),
            Limit::Syntax,
        ));
    }
    if machine.exhausted {
        evidence
            .open
            .get_or_insert(("ripr's reading budget ran out".to_string(), Limit::Syntax));
    }
    evidence
}

fn report(
    id: usize,
    site: &Site,
    index: &SourceIndex,
    suite: &Suite,
    machine: &Machine<'_>,
) -> Report {
    let text = index.files.get(site.file).map_or("", |f| f.text.as_str());
    let path = index.files.get(site.file).map_or("", |f| f.path.as_str());
    let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let expression = squash(slice(text, &site.span));
    let owner = index.methods.get(site.owner);
    let mut report = Report {
        file: path.to_string(),
        line: site.line,
        owner: owner.map_or(String::new(), |m| m.signature(text)),
        place: None,
        behavior: site.behavior,
        expression,
        before: site.before.as_deref().map(squash),
        verdict: Verdict::StaticUnknown,
        reach: String::new(),
        infect: String::new(),
        reveal: String::new(),
        related: Vec::new(),
        missing: None,
        suggestion: None,
        limit: None,
        next_step: String::new(),
        other_methods: Vec::new(),
        indirect: None,
    };
    let Some(owner) = owner else { return report };
    if let Some(why) = owner.generated {
        let reason = format!(
            "this method is produced by {why}, so its final name and signature are not in the source"
        );
        report.reach = reason.clone();
        report.limit = Some((Limit::MacroExpansion, reason));
        report.next_step = "ripr cannot read which generated method changed. Check by hand that a test calls each generated name with an input that takes the changed branch.".to_string();
        return report;
    }
    if index.files.get(site.file).is_some_and(|f| f.damaged) {
        let reason = format!("{path} did not parse cleanly");
        report.reach = reason.clone();
        report.limit = Some((Limit::Syntax, reason));
        report.next_step = "Fix the syntax error, or check this change by hand.".to_string();
        return report;
    }
    let evidence = gather(id, site, index, suite, machine);
    for (root, other) in &evidence.elsewhere {
        let Some(other) = index.methods.get(*other) else {
            continue;
        };
        let other_text = index.files.get(other.file).map_or("", |f| f.text.as_str());
        let types: Vec<String> = root
            .args
            .iter()
            .map(|a| a.ty().map_or("?".to_string(), |t| t.show()))
            .collect();
        let line = format!(
            "`{}` ({}) selects {} at line {}",
            root.text,
            types.join(", "),
            other.signature(other_text),
            other.line
        );
        if report.other_methods.len() < 3 && !report.other_methods.contains(&line) {
            report.other_methods.push(line);
        }
    }
    report.indirect.clone_from(&evidence.indirect);
    report.related = related(&evidence, suite, site);
    report.place = report
        .related
        .first()
        .map(|r| (r.file.clone(), r.line, r.testset.clone()));
    unreached(&mut report, &evidence, owner.name.as_str());
    if evidence.certain.is_empty() {
        return report;
    }
    let owner_calls: BTreeSet<&str> = evidence
        .certain
        .iter()
        .map(|(_, root)| root.text.as_str())
        .collect();
    report.reach = format!(
        "{} test call{} this method; for example `{}`",
        owner_calls.len(),
        if owner_calls.len() == 1 {
            " reaches"
        } else {
            "s reach"
        },
        owner_calls.iter().next().unwrap_or(&"")
    );
    match site.behavior {
        Behavior::Boundary => boundary(id, &mut report, &evidence, site, index, machine),
        Behavior::Value => changed_value(id, &mut report, &evidence, site, index, machine),
    }
    report
}

/// Fills the report for a change no readable test certainly reaches.
fn unreached(report: &mut Report, evidence: &Evidence<'_>, name: &str) {
    let indirect = evidence
        .indirect
        .clone()
        .map(|why| (why, Limit::DispatchUnresolved));
    if let Some((why, limit)) = &evidence.open.clone().or(indirect) {
        report.verdict = Verdict::StaticUnknown;
        report.reach = format!("ripr could not tell whether a test reaches this method: {why}");
        report.limit = Some((*limit, why.clone()));
        report.next_step = format!(
            "Check by hand whether a test calls `{name}` with arguments that select this method and reach the changed line."
        );
    } else if !evidence.possible.is_empty() {
        report.verdict = Verdict::StaticUnknown;
        let why = "a test may reach this line, but only through a condition or loop ripr could not evaluate".to_string();
        report.reach = why.clone();
        report.limit = Some((Limit::Values, why));
        report.next_step = format!(
            "Check by hand that a test of `{name}` takes the branch containing the changed line."
        );
    } else if !evidence.entered.is_empty() {
        report.verdict = Verdict::NoStaticPath;
        report.reach =
            "tests call this method, but none of the calls ripr read takes the branch with the changed line".to_string();
        report.next_step = format!(
            "Add a test of `{name}` whose arguments take the branch containing the changed line, and assert its result."
        );
    } else if !evidence.elsewhere.is_empty() {
        report.verdict = Verdict::NoStaticPath;
        report.reach =
            format!("tests call `{name}`, but every call selects a different method of it");
        report.next_step = format!(
            "Add a test that calls `{name}` with argument types that select this method, and assert its result."
        );
    } else {
        report.verdict = Verdict::NoStaticPath;
        report.reach = if evidence.mentioned {
            format!(
                "tests use code that mentions `{name}`, but no call ripr read reaches this method"
            )
        } else {
            format!("no test file mentions `{name}` or a package function that calls it")
        };
        report.next_step = format!(
            "Add a test that calls `{name}` so it reaches this method, and assert its result."
        );
    }
}

fn related(evidence: &Evidence<'_>, suite: &Suite, site: &Site) -> Vec<Related> {
    let mut out: Vec<Related> = Vec::new();
    let show = |hit: &Hit| {
        let (a, b) = hit.operands.as_ref()?;
        (site.behavior == Behavior::Boundary)
            .then(|| Some(format!("{} vs {}", a.source()?, b.source()?)))
            .flatten()
    };
    let calls = evidence
        .certain
        .iter()
        .map(|(hit, root)| (*root, show(hit)));
    let calls = calls.chain(evidence.entered.iter().map(|root| (*root, None)));
    for (root, values) in calls {
        let file = suite.files.get(root.file).map_or("", |f| f.path.as_str());
        let direct = matches!(root.selection, Selection::Selected(m) if m == site.owner);
        let best = root.oracles.iter().max_by_key(|(oracle, ..)| oracle.grip());
        let entry = Related {
            file: file.to_string(),
            line: best.map_or(root.line, |(_, _, line)| *line),
            testset: root.testset.join(" / "),
            assertion: best.map_or_else(|| root.text.clone(), |(_, text, _)| text.clone()),
            oracle: best.map(|(oracle, ..)| oracle.clone()),
            direct,
            values,
        };
        let seen = out.iter().any(|r| {
            r.file == entry.file && r.line == entry.line && r.assertion == entry.assertion
        });
        if !seen {
            out.push(entry);
        }
    }
    out.sort_by_key(|r| {
        (
            !r.direct,
            std::cmp::Reverse(r.oracle.as_ref().map(Oracle::grip)),
            r.line,
        )
    });
    out
}

fn equal(hit: &Hit) -> Option<bool> {
    let (a, b) = hit.operands.as_ref()?;
    match (a.num(), b.num()) {
        // NaN is unordered, so it is never the equal case.
        (Some(a), Some(b)) => Some(a.order(b) == Some(std::cmp::Ordering::Equal)),
        _ => None,
    }
}

fn best_grip(root: &Root) -> Option<Grip> {
    root.oracles.iter().map(|(oracle, ..)| oracle.grip()).max()
}

fn boundary(
    id: usize,
    report: &mut Report,
    evidence: &Evidence<'_>,
    site: &Site,
    index: &SourceIndex,
    machine: &Machine<'_>,
) {
    let root_ex = index.files.get(site.file).map(|f| &f.root);
    let text = index.files.get(site.file).map_or("", |f| f.text.as_str());
    let (left, right) = root_ex
        .and_then(|root| sides(root, &site.span))
        .map_or((String::new(), String::new()), |(a, b)| {
            (slice(text, &a).to_string(), slice(text, &b).to_string())
        });
    let tie = root_ex.is_some_and(|root| selects_compared_value(root, &site.span, text));
    let at_boundary: Vec<_> = evidence
        .certain
        .iter()
        .filter(|(hit, _)| equal(hit) == Some(true))
        .collect();
    let noticing = at_boundary.iter().find(|(_, root)| {
        best_grip(root) == Some(Grip::Value)
            && differs(id, root, machine, Alter::Negate) != Some(false)
    });
    let blind = evidence
        .certain
        .iter()
        .map(|(hit, _)| *hit)
        .chain(evidence.possible.iter().copied())
        .any(|hit| equal(hit).is_none() || (!hit.certain && equal(hit) == Some(true)));
    if let Some((_, root)) = noticing {
        report.verdict = Verdict::Exposed;
        report.infect = format!("`{}` makes `{left}` equal `{right}`", root.text);
        report.reveal = "that call's result is asserted".to_string();
        report.next_step =
            "A test already asserts the result at the changed boundary. No new test is suggested."
                .to_string();
        return;
    }
    if tie {
        report.verdict = Verdict::InfectionUnknown;
        report.infect = format!(
            "the comparison only chooses between `{left}` and `{right}`, so the equal case gives the same value either way (signed zero aside)"
        );
        report.limit = Some((Limit::SameResult, report.infect.clone()));
        report.next_step = "An equality test is unlikely to notice this change. Check that tests cover both orders of the compared values.".to_string();
        return;
    }
    let opaque = at_boundary
        .iter()
        .any(|(_, root)| best_grip(root) == Some(Grip::Unread));
    if let Some((_, root)) = at_boundary.first()
        && evidence.open.is_none()
        && !blind
        && !opaque
    {
        if differs(id, root, machine, Alter::Negate) == Some(false) {
            report.verdict = Verdict::InfectionUnknown;
            report.infect = format!(
                "`{}` reaches the boundary, and both sides give the same result there",
                root.text
            );
            report.limit = Some((Limit::SameResult, report.infect.clone()));
            report.next_step = "The equal case looks equivalent for the inputs ripr read. Check whether any input separates the two forms.".to_string();
            return;
        }
        report.verdict = if best_grip(root).is_some() {
            Verdict::WeaklyExposed
        } else {
            Verdict::ReachableUnrevealed
        };
        report.infect = format!("`{}` makes `{left}` equal `{right}`", root.text);
        let grip = root.oracles.iter().max_by_key(|(o, ..)| o.grip());
        report.reveal = grip.map_or(
            "no assertion reads that result".to_string(),
            |(oracle, ..)| format!("the assertion {}", oracle.describe()),
        );
        report.next_step = format!(
            "A test already reaches `{left} == {right}`. Assert the value of `{}` there.",
            root.text
        );
        report.suggestion = Some(format!("@test {} == <expected value>", root.text));
        return;
    }
    let suggestion = suggest(id, evidence, machine);
    let open = evidence.open.clone().or_else(|| {
        blind.then(|| {
            (
                "some tests reach this comparison with values ripr could not compute".to_string(),
                Limit::Values,
            )
        })
    });
    let call = match &suggestion {
        Suggestion::Call(call) => Some(call.clone()),
        _ => None,
    };
    if let Suggestion::Equivalent(call) = &suggestion {
        report.verdict = Verdict::InfectionUnknown;
        report.infect = format!(
            "at the boundary (`{call}`) both sides of the comparison lead to the same result"
        );
        report.limit = Some((Limit::SameResult, report.infect.clone()));
        report.next_step =
            "The equal case looks equivalent. Check whether any input separates the two forms."
                .to_string();
        return;
    }
    report.suggestion = call
        .as_ref()
        .map(|call| format!("@test {call} == <expected value>"));
    let example = call.map_or(String::new(), |call| format!(", for example `{call}`,"));
    if let Some((why, limit)) = open {
        report.verdict = Verdict::InfectionUnknown;
        if let Some((_, root)) = at_boundary.first() {
            // Reached, but by an assertion that does not check the value.
            let grip = root.oracles.iter().max_by_key(|(oracle, ..)| oracle.grip());
            let weak = grip.map_or("no assertion reads its result", |(oracle, ..)| {
                oracle.describe()
            });
            let call = call_source(root, &root.args).unwrap_or_else(|| root.text.clone());
            report.suggestion = Some(format!("@test {call} == <expected value>"));
            report.infect = format!(
                "`{}` makes `{left}` equal `{right}`: {weak}. Also, {why}",
                root.text
            );
            report.next_step = format!(
                "Check whether another test asserts the value at `{left} == {right}`. If none does, assert the value of `{call}`."
            );
        } else {
            report.infect =
                format!("no call ripr could read makes `{left}` equal `{right}`, but {why}");
            report.next_step = format!(
                "Check whether a test covers `{left} == {right}`. If none does, add one{example} and assert the exact result."
            );
        }
        report.limit = Some((limit, why));
        return;
    }
    report.verdict = Verdict::WeaklyExposed;
    let values: BTreeSet<String> = evidence
        .certain
        .iter()
        .filter_map(|(hit, _)| {
            let (a, b) = hit.operands.as_ref()?;
            Some(format!("{} vs {}", a.source()?, b.source()?))
        })
        .collect();
    let shown: Vec<String> = values.iter().take(4).cloned().collect();
    report.infect = format!(
        "tests reach `{left}` vs `{right}` only with {}",
        shown.join(", ")
    );
    report.reveal =
        "existing assertions read these calls, but none of them sees the equal case".to_string();
    report.missing = Some((
        format!("{left} == {right}"),
        format!("no test input reaches `{left} == {right}`"),
    ));
    let place = report
        .place
        .as_ref()
        .map_or(String::new(), |(file, line, _)| {
            format!(" next to {file}:{line}")
        });
    report.next_step = format!(
        "Add a test where `{left} == {right}`{example} and assert the exact result{place}."
    );
}

/// Whether altering the change alters this call's result.
fn differs(id: usize, root: &Root, machine: &Machine<'_>, alter: Alter) -> Option<bool> {
    let now = machine.replay(&root.key, &root.args, &root.keywords, None);
    let then = machine.replay(&root.key, &root.args, &root.keywords, Some((id, alter)));
    if now.threw != then.threw {
        return Some(true);
    }
    now.value.equal(&then.value).map(|same| !same)
}

enum Suggestion {
    /// A call, checked by reading it, that reaches the equal case.
    Call(String),
    /// The equal case is reachable and changes nothing.
    Equivalent(String),
    None,
}

/// Looks for a small edit to an existing call that lands on the boundary.
fn suggest(id: usize, evidence: &Evidence<'_>, machine: &Machine<'_>) -> Suggestion {
    let mut equivalent = None;
    let plain = |root: &Root| {
        root.args.iter().all(|a| {
            a.ty()
                .is_some_and(|t| matches!(t.name.as_str(), "Int64" | "Float64" | "Array"))
        })
    };
    let mut roots: Vec<_> = evidence.certain.iter().collect();
    roots.sort_by_key(|(_, root)| (!plain(root), root.args.len(), root.file, root.line));
    let mut tried = BTreeSet::new();
    for (hit, root) in roots.into_iter().take(24) {
        let mut values: Vec<Num> = Vec::new();
        if let Some((a, b)) = &hit.operands {
            values.extend(b.num());
            values.extend(a.num());
        }
        values.extend(root.args.iter().filter_map(Val::num));
        let near: Vec<Num> = values
            .iter()
            .flat_map(|v| match v {
                Num::Int(v) => [v.checked_add(1), v.checked_sub(1), v.checked_neg()]
                    .into_iter()
                    .flatten()
                    .map(Num::Int)
                    .collect(),
                Num::Float(v) => vec![Num::Float(-v)],
            })
            .collect();
        values.extend(near);
        values.extend([0, 1, 2].map(Num::Int));
        for (position, arg) in root.args.iter().enumerate() {
            let Val::Num(ty, _) = arg else { continue };
            for value in &values {
                let candidate = convert(ty, &Val::Num(ty.clone(), *value));
                if candidate.num().is_none() {
                    continue;
                }
                let mut args = root.args.clone();
                if let Some(slot) = args.get_mut(position) {
                    *slot = candidate;
                }
                let Some(source) = call_source(root, &args) else {
                    continue;
                };
                if !tried.insert(source.clone()) || tried.len() > 400 {
                    continue;
                }
                let replay = machine.replay(&root.key, &args, &root.keywords, None);
                let lands = replay
                    .hits
                    .iter()
                    .any(|h| h.site == id && h.certain && equal(h) == Some(true));
                if !lands {
                    continue;
                }
                let altered =
                    machine.replay(&root.key, &args, &root.keywords, Some((id, Alter::Negate)));
                let same = replay.threw == altered.threw
                    && (replay.threw || replay.value.equal(&altered.value) == Some(true));
                if same {
                    equivalent.get_or_insert(source);
                } else {
                    return Suggestion::Call(source);
                }
            }
        }
    }
    equivalent.map_or(Suggestion::None, Suggestion::Equivalent)
}

fn call_source(root: &Root, args: &[Val]) -> Option<String> {
    let args: Option<Vec<String>> = args.iter().map(Val::source).collect();
    let mut inside = args?.join(", ");
    let keywords: Option<Vec<String>> = root
        .keywords
        .iter()
        .map(|(name, value)| Some(format!("{name}={}", value.source()?)))
        .collect();
    let keywords = keywords?;
    if !keywords.is_empty() {
        inside = format!("{inside}; {}", keywords.join(", "));
    }
    // A loop variable is not a usable name in a new test.
    let name = root.key.trim_start_matches('~');
    let callee = if root.qualified.rsplit('.').next() == Some(name) {
        root.qualified.clone()
    } else {
        return None;
    };
    Some(format!("{callee}({inside})"))
}

fn sides(root: &Ex, span: &Span) -> Option<(Span, Span)> {
    if let Some(Kind::Binary(_, a, b)) = node_at(root, span).map(|ex| &*ex.kind) {
        return Some((a.span.clone(), b.span.clone()));
    }
    let mut found = None;
    root.walk(&mut |ex| {
        if let Kind::Chain(operands, _) = &*ex.kind {
            for pair in operands.windows(2) {
                if let [a, b] = pair
                    && a.span.start == span.start
                    && b.span.end == span.end
                {
                    found = Some((a.span.clone(), b.span.clone()));
                }
            }
        }
    });
    found
}

/// `a < b ? a : b`, `ifelse(a < b, a, b)` and `if a < b; b = a; end`.
fn selects_compared_value(root: &Ex, span: &Span, text: &str) -> bool {
    let Some((a, b)) = sides(root, span) else {
        return false;
    };
    let compared = [slice(text, &a).trim(), slice(text, &b).trim()];
    let same = |ex: &Ex| compared.contains(&slice(text, &ex.span).trim());
    let encloses = |ex: &Ex| ex.span.start <= span.start && span.end <= ex.span.end;
    fn picks(ex: &Ex, same: &dyn Fn(&Ex) -> bool) -> bool {
        match &*ex.kind {
            Kind::Block(list) => matches!(list.as_slice(), [only] if picks(only, same)),
            Kind::Assign(op, target, value) => op == "=" && same(target) && same(value),
            Kind::Call(call) if call.callee.name() == Some("ifelse") => {
                call.args.iter().skip(1).all(|arg| picks(arg, same))
            }
            _ => same(ex),
        }
    }
    let mut found = false;
    root.walk(&mut |ex| match &*ex.kind {
        Kind::If(cond, then, other) if encloses(cond) => {
            found |= picks(then, &same) && other.as_ref().is_none_or(|other| picks(other, &same));
        }
        Kind::Call(call) if call.callee.name() == Some("ifelse") => {
            if let [cond, a, b] = call.args.as_slice()
                && encloses(cond)
            {
                found |= picks(a, &same) && picks(b, &same);
            }
        }
        _ => {}
    });
    found
}

/// Whether the changed expression is visibly part of the returned value.
fn flows_to_result(body: &Ex, span: &Span) -> bool {
    fn inside(ex: &Ex, span: &Span) -> bool {
        ex.span.start <= span.start && span.end <= ex.span.end
    }
    fn tail(ex: &Ex, span: &Span) -> bool {
        match &*ex.kind {
            Kind::Block(list) => {
                list.last().is_some_and(|last| tail(last, span))
                    || list.iter().any(|item| returned(item, span))
            }
            Kind::If(cond, then, other) => {
                inside(cond, span)
                    || tail(then, span)
                    || other.as_ref().is_some_and(|other| tail(other, span))
            }
            Kind::For(..) | Kind::While(..) => false,
            Kind::Macro(_, args) => args.last().is_some_and(|last| tail(last, span)),
            _ => inside(ex, span),
        }
    }
    fn returned(ex: &Ex, span: &Span) -> bool {
        let mut found = false;
        ex.walk(&mut |node| {
            if let Kind::Return(Some(value)) = &*node.kind {
                found |= inside(value, span);
            }
        });
        found
    }
    if tail(body, span) || returned(body, span) {
        return true;
    }
    // One step through a local: `y = changed; ...; f(y)`.
    let mut names = BTreeSet::new();
    body.walk(&mut |ex| {
        if let Kind::Assign(_, target, value) = &*ex.kind
            && inside(value, span)
            && let Some(name) = target.name()
        {
            names.insert(name.to_string());
        }
    });
    let mut found = false;
    body.walk(&mut |ex| {
        if ex.name().is_some_and(|name| names.contains(name)) {
            found |= tail(body, &ex.span) || returned(body, &ex.span);
        }
    });
    found
}

fn changed_value(
    id: usize,
    report: &mut Report,
    evidence: &Evidence<'_>,
    site: &Site,
    index: &SourceIndex,
    machine: &Machine<'_>,
) {
    let flows = index
        .methods
        .get(site.owner)
        .and_then(|m| m.def.body.as_ref())
        .is_some_and(|body| flows_to_result(body, &site.span));
    let checked: Vec<&Root> = evidence
        .certain
        .iter()
        .map(|(_, root)| *root)
        .filter(|root| best_grip(root) == Some(Grip::Value))
        .collect();
    let mut same_everywhere = !checked.is_empty();
    let mut noticing = None;
    for root in &checked {
        match differs(id, root, machine, Alter::Swap) {
            Some(false) => {}
            other => {
                same_everywhere = false;
                if noticing.is_none() || other == Some(true) {
                    noticing = Some((*root, other == Some(true)));
                }
            }
        }
    }
    if let Some((root, shown)) = noticing {
        report.infect = if shown {
            format!(
                "`{}` gives a different result when this operator changes",
                root.text
            )
        } else {
            format!("`{}` evaluates the changed code", root.text)
        };
        report.reveal = "that call's result is asserted".to_string();
        if flows || shown {
            report.verdict = Verdict::Exposed;
            report.next_step =
                "A test already asserts a value the changed code feeds. No new test is suggested."
                    .to_string();
        } else {
            report.verdict = Verdict::PropagationUnknown;
            let why = "ripr could not follow the changed value to the asserted result".to_string();
            report.limit = Some((Limit::Values, why));
            report.next_step =
                "Check that an asserted result depends on the changed value.".to_string();
        }
        return;
    }
    let opaque = evidence
        .certain
        .iter()
        .find(|(_, r)| best_grip(r) == Some(Grip::Unread));
    let open = evidence.open.clone().or_else(|| {
        // A call that may reach this code and is asserted could notice it.
        let maybe = evidence
            .possible
            .iter()
            .filter_map(|hit| machine.roots.get(hit.root));
        if let Some(root) = maybe
            .into_iter()
            .find(|root| best_grip(root) >= Some(Grip::Unread))
        {
            return Some((
                format!(
                    "`{}` may also reach it, through a branch or loop ripr could not evaluate",
                    root.text
                ),
                Limit::Values,
            ));
        }
        opaque.map(|(_, root)| {
            (
                format!(
                    "the result of `{}` goes to a helper ripr does not read",
                    root.text
                ),
                Limit::OpaqueHelper,
            )
        })
    });
    if let Some((why, limit)) = open {
        report.verdict = Verdict::InfectionUnknown;
        report.infect = format!("no assertion ripr could read checks this value, but {why}");
        report.limit = Some((limit, why));
        report.next_step = "Check whether an existing test asserts the value this code computes. If none does, assert one exact value.".to_string();
        return;
    }
    if same_everywhere {
        report.verdict = Verdict::InfectionUnknown;
        report.infect = "every asserted input gives the same result with this operator changed, for example because the other operand is 0 or 1".to_string();
        report.limit = Some((Limit::SameResult, report.infect.clone()));
        report.next_step =
            "Add an input for which this operator matters, and assert the exact result."
                .to_string();
        return;
    }
    let strongest = evidence
        .certain
        .iter()
        .flat_map(|(_, root)| root.oracles.iter().map(move |oracle| (root, oracle)))
        .max_by_key(|(_, (oracle, ..))| oracle.grip());
    report.infect = "tests evaluate the changed code".to_string();
    match strongest {
        Some((root, (oracle, text, _))) => {
            report.verdict = Verdict::WeaklyExposed;
            report.reveal = format!("the strongest assertion, `{text}`, {}", oracle.describe());
            report.missing = Some((
                format!("the value of {}", root.text),
                "tests reach this code but none asserts the value it computes".to_string(),
            ));
            report.suggestion = Some(format!("@test {} ≈ <expected value>", root.text));
            report.next_step = format!(
                "Assert the value of `{}`, not only what the current assertion checks. Take the expected value from the specification or an independent calculation, not from the changed code.",
                root.text
            );
        }
        None => {
            report.verdict = Verdict::ReachableUnrevealed;
            report.reveal = "no assertion reads the result of those calls".to_string();
            report.next_step =
                "Assert the result of an existing call that reaches this code.".to_string();
        }
    }
}
