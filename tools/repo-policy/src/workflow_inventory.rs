//! Static upload inventory for the workflow policy report. Use parser events so
//! decoded duplicate keys can be rejected before insertion into a map.
use crate::PolicyDisclosure;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use yaml_rust2::parser::{Event, Parser};
use yaml_rust2::scanner::{Marker, Scanner, TScalarStyle, Token, TokenType};

type Map = BTreeMap<String, Node>;

struct Node {
    mark: Marker,
    value: Value,
}

enum Value {
    Scalar(String),
    Sequence(Vec<Node>),
    Mapping(Map),
}

fn at(mark: Marker, message: impl std::fmt::Display) -> String {
    format!("{}:{}: {message}", mark.line(), mark.col() + 1)
}

impl Node {
    fn map(&self) -> Result<&Map, String> {
        match &self.value {
            Value::Mapping(map) => Ok(map),
            _ => Err(at(self.mark, "expected a mapping")),
        }
    }

    fn scalar(&self) -> Result<&str, String> {
        match &self.value {
            Value::Scalar(value) => Ok(value),
            _ => Err(at(self.mark, "expected a scalar")),
        }
    }

    fn field(&self, name: &str) -> Result<Option<&Node>, String> {
        let mut matches = self
            .map()?
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case(name));
        let field = matches.next().map(|(_, value)| value);
        if let Some((_, second)) = matches.next() {
            return Err(at(second.mark, format!("ambiguous field {name:?}")));
        }
        Ok(field)
    }

    fn require(&self, name: &str) -> Result<&Node, String> {
        self.field(name)?
            .ok_or_else(|| at(self.mark, format!("missing {name:?}")))
    }

    fn inputs(&self) -> Result<BTreeMap<String, String>, String> {
        let mut result = BTreeMap::new();
        if let Some(inputs) = self.field("with")? {
            for (key, value) in inputs.map()? {
                result.insert(key.clone(), value.scalar()?.to_owned());
            }
        }
        Ok(result)
    }
}

// yaml-rust2 0.10.4's scanner can supply one LF at EOF even when there
// was no break in the content. For empty blocks it marks the indicator,
// otherwise it marks the first content character (and thus the indent).
fn synthetic_break(source: &str, start: Marker, end: Marker, value: &str) -> bool {
    if value.trim_matches('\n').is_empty() {
        // Clip an empty block to nothing. Keep only real blank lines after
        // the header, never the line break that terminates the header.
        let header = source.trim_end().rsplit(['\n', '\r']).next().unwrap_or("");
        let keep = header
            .chars()
            .skip(start.col())
            .take_while(|ch| !ch.is_whitespace())
            .any(|ch| ch == '+');
        return value == "\n" && (!keep || end.line() == start.line() + 1);
    }
    end.col() >= start.col().max(1)
}

// Parser events discard directives and the ':' marker. Check these tokens
// on the same in-memory text. Only adjust a block that reached physical EOF,
// never one followed by a comment, a document marker or another field.
fn check_tokens(source: &str) -> Result<Option<Marker>, String> {
    let mut scanner = Scanner::new(source.chars());
    let mut key = None;
    let mut last_block = None;
    while let Some(Token(mark, token)) = scanner
        .next_token()
        .map_err(|e| at(*e.marker(), e.info()))?
    {
        match token {
            TokenType::VersionDirective(..) | TokenType::TagDirective(..) => {
                return Err(at(mark, "unsupported YAML directive"));
            }
            TokenType::Key => key = Some(mark),
            TokenType::Scalar(style, value) => {
                // The implicit key marker coincides with the scalar. An
                // explicit '?' key starts before it and can span lines.
                if key != Some(mark) {
                    key = None;
                }
                if style == TScalarStyle::Plain && value.contains('\u{feff}') {
                    return Err(at(mark, "unexpected byte order mark in plain scalar"));
                }
                if matches!(style, TScalarStyle::Literal | TScalarStyle::Folded)
                    && value.ends_with('\n')
                {
                    last_block = Some((mark, scanner.mark(), value));
                }
            }
            TokenType::Value if key.take().is_some_and(|k| k.line() != mark.line()) => {
                return Err(at(mark, "multiline implicit YAML key"));
            }
            TokenType::StreamEnd => {
                if let Some((start, end, value)) = last_block
                    && end.index() == mark.index()
                    && synthetic_break(source, start, end, &value)
                {
                    return Ok(Some(start));
                }
                return Ok(None);
            }
            _ => key = None,
        }
    }
    Ok(None)
}

struct Document<'a> {
    parser: Parser<std::str::Chars<'a>>,
    synthetic_break: Option<Marker>,
}

impl Document<'_> {
    fn next(&mut self) -> Result<(Event, Marker), String> {
        let (mut event, mark) = self
            .parser
            .next_token()
            .map_err(|e| at(*e.marker(), e.info()))?;
        if self.synthetic_break == Some(mark)
            && let Event::Scalar(value, _, _, _) = &mut event
        {
            value.pop();
        }
        Ok((event, mark))
    }

    fn require_event(&mut self, wanted: Event, error: &str) -> Result<(), String> {
        let (event, mark) = self.next()?;
        if event == wanted {
            Ok(())
        } else {
            Err(at(mark, error))
        }
    }

    fn node(&mut self, (event, mark): (Event, Marker), depth: usize) -> Result<Node, String> {
        if depth > 64 {
            return Err(at(mark, "unsupported YAML nesting beyond 64 levels"));
        }
        let value = match event {
            Event::Scalar(value, _, 0, None) => Value::Scalar(value),
            Event::MappingStart(0, None) => {
                let mut map = Map::new();
                loop {
                    let key = self.next()?;
                    if key.0 == Event::MappingEnd {
                        break;
                    }
                    let key_mark = key.1;
                    let (name, style) = match key.0 {
                        Event::Scalar(name, style, 0, None) => (name, style),
                        _ => {
                            return Err(at(
                                key_mark,
                                "unsupported complex, anchored, tagged or alias mapping key",
                            ));
                        }
                    };
                    // Quoted "<<" is an ordinary string key. Compare decoded
                    // text for duplicates regardless of the original spelling.
                    if style == TScalarStyle::Plain && name == "<<" {
                        return Err(at(key_mark, "unsupported merge key"));
                    }
                    if map.contains_key(&name) {
                        return Err(at(key_mark, format!("duplicate mapping key {name:?}")));
                    }
                    let item = self.next()?;
                    let child = self
                        .node(item, depth + 1)
                        .map_err(|error| format!("{error} in {name:?}"))?;
                    map.insert(name, child);
                }
                Value::Mapping(map)
            }
            Event::SequenceStart(0, None) => {
                let mut items = Vec::new();
                loop {
                    let item = self.next()?;
                    if item.0 == Event::SequenceEnd {
                        break;
                    }
                    let child = self
                        .node(item, depth + 1)
                        .map_err(|error| format!("{error} at index {}", items.len()))?;
                    items.push(child);
                }
                Value::Sequence(items)
            }
            Event::Alias(_) => return Err(at(mark, "unsupported YAML alias")),
            Event::Scalar(_, _, _, Some(_))
            | Event::MappingStart(_, Some(_))
            | Event::SequenceStart(_, Some(_)) => return Err(at(mark, "unsupported YAML tag")),
            Event::Scalar(..) | Event::MappingStart(..) | Event::SequenceStart(..) => {
                return Err(at(mark, "unsupported YAML anchor"));
            }
            _ => return Err(at(mark, "expected a YAML node")),
        };
        Ok(Node { mark, value })
    }
}

fn parse(source: &str) -> Result<Node, String> {
    // The scanner uses NUL for EOF. Reject characters outside YAML's source
    // character set before passing a document to it, including trailing bytes.
    if let Some((offset, _)) = source.char_indices().find(|(_, ch)| {
        !matches!(ch,
        '\t' | '\n' | '\r' | '\u{20}'..='\u{7e}' | '\u{85}' | '\u{a0}'..='\u{d7ff}' |
        '\u{e000}'..='\u{fffd}' | '\u{10000}'..='\u{10ffff}')
    }) {
        return Err(format!("byte {offset}: invalid YAML source character"));
    }
    // A single leading byte order mark is a stream prefix. The caller still
    // hashes the complete original bytes, including that prefix.
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let mut doc = Document {
        parser: Parser::new_from_str(source),
        synthetic_break: check_tokens(source)?,
    };
    doc.require_event(Event::StreamStart, "expected YAML stream")?;
    doc.require_event(Event::DocumentStart, "empty YAML stream")?;
    let first = doc.next()?;
    let root = doc.node(first, 0)?;
    doc.require_event(Event::DocumentEnd, "expected end of document")?;
    doc.require_event(Event::StreamEnd, "multiple YAML documents are unsupported")?;
    Ok(root)
}

#[derive(Serialize)]
struct Upload {
    owner: String,
    step: usize,
    line: usize,
    column: usize,
    uses: String,
    with: BTreeMap<String, String>,
}

#[derive(Serialize)]
struct Source {
    path: String,
    sha256: String,
    uploads: Vec<Upload>,
    // Unique call targets per source. A local path identifies the callsite
    // only: a checkout can supply different bytes at runtime.
    references: BTreeSet<String>,
}

impl Source {
    fn steps(&mut self, owner: &str, node: &Node) -> Result<(), String> {
        let Value::Sequence(steps) = &node.value else {
            return Err(at(node.mark, "expected a steps sequence"));
        };
        if steps.is_empty() {
            return Err(at(node.mark, "empty steps sequence"));
        }
        for (step, item) in steps.iter().enumerate() {
            self.step(owner, step, item)
                .map_err(|error| format!("{error} (owner {owner:?}, step {step})"))?;
        }
        Ok(())
    }

    fn step(&mut self, owner: &str, step: usize, item: &Node) -> Result<(), String> {
        match (item.field("uses")?, item.field("run")?) {
            (Some(action), None) => {
                let uses = action.scalar()?;
                if uses.trim().is_empty() {
                    return Err(at(action.mark, "empty action reference"));
                }
                let (target, revision) = uses.split_once('@').unwrap_or((uses, ""));
                let upload = target.eq_ignore_ascii_case("actions/upload-artifact");
                // Validate every action's input shape, including sources with
                // no direct uploads. Retain only the direct producers' inputs.
                let with = item.inputs()?;
                if upload {
                    if revision.trim().is_empty() {
                        return Err(at(action.mark, "missing upload action revision"));
                    }
                    self.uploads.push(Upload {
                        owner: owner.to_owned(),
                        step,
                        line: action.mark.line(),
                        column: action.mark.col() + 1,
                        uses: uses.to_owned(),
                        with,
                    });
                } else {
                    self.references.insert(uses.to_owned());
                }
            }
            (None, Some(run)) => {
                if run.scalar()?.trim().is_empty() {
                    return Err(at(run.mark, "empty run command"));
                }
            }
            _ => return Err(at(item.mark, "step requires exactly one of uses or run")),
        }
        Ok(())
    }

    fn inspect(path: &str, source: &str, composite: bool) -> Result<Self, String> {
        let root = parse(source)?;
        let mut record = Self {
            path: path.to_owned(),
            sha256: format!("{:x}", Sha256::digest(source.as_bytes())),
            uploads: Vec::new(),
            references: BTreeSet::new(),
        };
        if composite {
            let runs = root.require("runs")?;
            let using = runs.require("using")?;
            if !using.scalar()?.eq_ignore_ascii_case("composite") {
                return Err(at(using.mark, "unsupported non-composite action"));
            }
            record.steps("runs", runs.require("steps")?)?;
        } else {
            let jobs = root.require("jobs")?;
            if jobs.map()?.is_empty() {
                return Err(at(jobs.mark, "empty jobs mapping"));
            }
            for (name, job) in jobs.map()? {
                if name.trim().is_empty() {
                    return Err(at(job.mark, "empty job key"));
                }
                match (job.field("steps")?, job.field("uses")?) {
                    (Some(steps), None) => record.steps(name, steps)?,
                    (None, Some(call)) => {
                        let target = call.scalar()?;
                        if target.trim().is_empty() {
                            return Err(at(call.mark, "empty reusable workflow reference"));
                        }
                        job.inputs().map_err(|e| format!("{e} (job {name:?})"))?;
                        record.references.insert(target.to_owned());
                    }
                    _ => return Err(at(job.mark, "job requires exactly one of steps or uses")),
                }
            }
        }
        Ok(record)
    }
}

pub(crate) fn disclosure(
    workflows: &[(String, String)],
    actions: &[(String, String)],
    violations: &mut Vec<String>,
) -> Result<PolicyDisclosure, String> {
    let mut items = Vec::new();
    let mut count = 0;
    let mut refused = 0;
    for (files, composite) in [(workflows, false), (actions, true)] {
        for (path, text) in files {
            let record = match Source::inspect(path, text, composite) {
                Ok(record) => record,
                Err(error) => {
                    violations.push(format!("{path}:{error}"));
                    refused += 1;
                    continue;
                }
            };
            count += record.uploads.len();
            items.push(serde_json::to_string(&record).map_err(|e| e.to_string())?);
        }
    }
    Ok(PolicyDisclosure {
        heading: "Direct artifact uploads".into(),
        intro: format!(
            "Discovered {} workflow(s) and {} action definition(s). Parsed {} source(s), refused {refused}, found {count} direct upload step(s) in parsed sources. Step ordinals are zero-based. Locations are one-based. Other action and reusable workflow references identify call targets only. Expressions, matrices, external sources and runtime checkouts are unresolved.",
            workflows.len(),
            actions.len(),
            items.len()
        ),
        items,
    })
}
