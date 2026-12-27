//! RIPR-SPEC-0247 rule 7: a call that gains a literal default, read by a test
//! that names the literal only as the payload.
//!
//! ```ts
//! if (position) devtools.setPosition(position)   // before
//! devtools.setPosition(position || 'bottom')     // after
//! ```
//!
//! `expect(setPositionMock).toHaveBeenCalledWith('bottom')` passes only when
//! some call hands `'bottom'` over. The owner names it once, on the changed
//! line; the old call passed the same expression without it; the test shows
//! that it leaves that value out ([`absent_value`]), so no prop or argument
//! carries the literal; and no other code can call the mock ([`sole_caller`]).
//! The mock need not be passed to the owner: it stands for the called method
//! of a class the test file replaces (`this.setPosition = setPositionMock`)
//! or spies on (`vi.spyOn(Devtools.prototype, 'setPosition')`).

mod absent_value;
mod module_scan;
mod old_version;
mod sole_caller;

pub(crate) use self::sole_caller::{Modules, RemovedLines};

use self::absent_value::{Input, OwnerNames, OwnerUses, Reading, Recorder};
use self::module_scan::{HOOK_PACKAGES, Load, Mention, ModuleScan, Use};
use self::old_version::ChangedCall;
use self::sole_caller::{Export, Walk};
use super::super::classifier::ts_mask_literals_and_comments;
use super::super::{TypeScriptMockPayload, TypeScriptMockPayloadKind, TypeScriptTest};
use super::{identifier_offsets, is_identifier_part, is_identifier_start};
use std::path::{Path, PathBuf};

/// The changed call and the mocks that stand for its method.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct NewDefault {
    method: String,
    /// The content of the string literal.
    literal: String,
    /// `||` or `??`.
    operator: &'static str,
    /// What the owner reads in front of the default.
    input: Input,
    /// The class whose instance the owner calls.
    class: Export,
    /// What the owner's module loads.
    owner_loads: Vec<Load>,
    /// The test files in which only the owner can call the method.
    files: Vec<TestFile>,
}

/// One test file that accounts for every call of the method.
#[derive(Clone, Debug, PartialEq, Eq)]
struct TestFile {
    file: PathBuf,
    uses: OwnerUses,
    /// The file-level mock that the replaced class holds as the method.
    mock: Option<String>,
    /// `Devtools.prototype`, when a spy on it sees the owner's call.
    spied: Option<String>,
}

/// The function that holds the changed line.
pub(crate) struct OwnerModule<'a> {
    pub(crate) name: &'a str,
    pub(crate) file: &'a Path,
    pub(crate) start_line: usize,
    /// The text of `file`.
    pub(crate) module: &'a str,
    pub(crate) modules: &'a Modules<'a>,
}

impl NewDefault {
    /// `removed` holds the lines the diff removes from the file.
    pub(super) fn read(
        line: &str,
        owner_source: &str,
        removed: &[String],
        owner: &OwnerModule<'_>,
    ) -> Option<Self> {
        let (receiver, method, argument) = whole_method_call(line)?;
        let (operator, (value, literal)) = ["||", "??"]
            .into_iter()
            .find_map(|operator| Some((operator, argument.rsplit_once(operator)?)))?;
        let value = value.trim();
        let literal = string_content(literal.trim())?;
        // A second place the literal comes from may satisfy the payload
        // without this line.
        if !is_path(value) || literal.is_empty() || spellings(owner_source, literal) != 1 {
            return None;
        }
        let scan = ModuleScan::read(owner.file, owner.module, method)?;
        let class = called_class(&scan, receiver, owner)?;
        let (input, object) = Input::find(owner.file, owner.module, owner.start_line, line, value)?;
        let mut others = vec![owner.name, class.name.as_str(), class.local.as_str()];
        others.extend(
            value
                .split('.')
                .map(|part| part.trim_end_matches(['?', '!'])),
        );
        others.extend(object.as_deref());
        let call = ChangedCall {
            receiver,
            method,
            value,
            literal,
            others,
        };
        // A name the body takes from a parameter has no other binding the old
        // call could have read.
        if !call.is_the_only_source(removed) || (object.is_some() && !scan.bound_once(value)) {
            return None;
        }
        Some(Self {
            method: method.to_string(),
            literal: literal.to_string(),
            operator,
            input,
            class,
            owner_loads: scan.loads,
            files: Vec::new(),
        })
    }

    /// Records what `source`, the text of a test file, puts in place of the
    /// method, when nothing but the owner can call it from there.
    pub(super) fn admit_file(&mut self, file: &Path, source: &str, owner: &OwnerModule<'_>) {
        let admitted = owner.modules.with_walk(&self.method, owner, |walk| {
            self.read_file(file, source, owner, walk)
        });
        self.files.extend(admitted);
    }

    fn read_file(
        &self,
        file: &Path,
        source: &str,
        owner: &OwnerModule<'_>,
        walk: &Walk<'_>,
    ) -> Option<TestFile> {
        let scan = ModuleScan::read(file, source, &self.method)?;
        if scan.opaque || scan.opaque_load || scan.calls_or_reads_the_method() != 0 {
            return None;
        }
        // A replaced hook gets the instance in its dependency list, and a
        // manual mock is a module this rule does not read.
        if scan
            .replaced
            .iter()
            .any(|(module, _)| HOOK_PACKAGES.contains(&module.as_str()))
            || (scan.replaced_without_factory && owner.modules.has_manual_mocks())
        {
            return None;
        }
        // The file can change an element's props, read the instance from a
        // mock, or give a runner name or `undefined` its own meaning.
        if scan.rebuilds_elements
            || scan.reads_mocked_this
            || scan.this_escapes
            || !scan.runner_names_are_the_runners()
        {
            return None;
        }
        // A load whose names this rule does not know, outside a test or of the
        // owner itself.
        if scan.loads.iter().any(|load| {
            load.unbound
                && walk.is_workspace(file, &load.specifier)
                && (load.test.is_none() || walk.loads_owner(file, &load.specifier))
                && !walk.same_module(&self.class, file, &load.specifier)
        }) {
            return None;
        }
        // Another module that a test loads while it runs can use the owner in
        // that test, and only there.
        let (loads, unseen): (Vec<Load>, Vec<Load>) =
            scan.loads.iter().cloned().partition(|load| {
                load.test.is_none()
                    || walk.loads_owner(file, &load.specifier)
                    || !walk.is_workspace(file, &load.specifier)
            });
        if !self.leaves_the_class_alone(file, &scan, walk) {
            return None;
        }
        let mut known = OwnerNames::new(owner.name);
        for load in &scan.loads {
            if !walk.is_workspace(file, &load.specifier) {
                continue;
            }
            for (export, local) in &load.names {
                if export == "*" {
                    known.namespaces.push(local.clone());
                } else if export == owner.name
                    || (export == "default" && walk.loads_owner(file, &load.specifier))
                {
                    known.functions.push(local.clone());
                }
            }
        }
        let reading = Reading {
            input: &self.input,
            nullish: self.operator == "??",
            default: &self.literal,
        };
        let mut uses = OwnerUses::read(file, source, known, &reading)?;
        uses.clears.clone_from(&scan.clears);
        uses.unseen(unseen.into_iter().filter_map(|load| load.test));
        for mention in &scan.mentions {
            if let Mention::Spied(test) = mention {
                uses.spies.push(test.clone());
            }
        }
        let replacements: Vec<&(String, Vec<String>)> = scan
            .replaced
            .iter()
            .filter(|(module, _)| walk.same_module(&self.class, file, module))
            .collect();
        let roots = |class: Option<(PathBuf, Vec<Load>)>| {
            let mut roots = vec![
                (file.to_path_buf(), loads.clone()),
                (owner.file.to_path_buf(), self.owner_loads.clone()),
            ];
            roots.extend(class);
            roots
        };
        let (mut mock, mut spied) = (None, None);
        match replacements.as_slice() {
            [(module, exports)] => {
                let once = exports
                    .iter()
                    .filter(|name| **name == self.class.name)
                    .count()
                    == 1;
                if once && walk.is_closed(file, &roots(None), &self.class, None) {
                    mock = self.only_mock(&scan, module, source);
                }
            }
            [] => {
                if let Some((class, class_file, class_loads)) = walk.plain_class(&self.class)
                    && walk.is_closed(
                        file,
                        &roots(Some((class_file, class_loads))),
                        &self.class,
                        Some(&class),
                    )
                {
                    spied = scan
                        .loads
                        .iter()
                        .filter(|load| walk.same_module(&self.class, file, &load.specifier))
                        .flat_map(|load| &load.names)
                        .find(|(export, local)| {
                            *export == self.class.name && scan.bound_once(local)
                        })
                        .map(|(_, local)| format!("{local}.prototype"));
                }
            }
            _ => {}
        }
        (mock.is_some() || spied.is_some()).then(|| TestFile {
            file: file.to_path_buf(),
            uses,
            mock,
            spied,
        })
    }

    /// Whether the test file only checks the class or names its prototype. An
    /// instance it makes, or takes from the mocked class, can be handed on.
    fn leaves_the_class_alone(&self, file: &Path, scan: &ModuleScan, walk: &Walk<'_>) -> bool {
        scan.loads
            .iter()
            .filter(|load| {
                walk.is_workspace(file, &load.specifier)
                    || walk.same_module(&self.class, file, &load.specifier)
            })
            .flat_map(|load| &load.names)
            .filter(|(export, _)| *export == self.class.name || export == "*")
            .all(|(_, local)| {
                scan.uses_of(local).all(|how| match how {
                    Use::Expected => true,
                    // `mod.Devtools` or `Devtools.mock.instances`.
                    Use::Member(member) => {
                        *member != self.class.name && !["[]", "mock"].contains(&member.as_str())
                    }
                    _ => false,
                })
            })
    }

    /// The `const mock = vi.fn(..)` that the replaced class holds as the
    /// method and that the file otherwise only checks or resets.
    fn only_mock(&self, scan: &ModuleScan, module: &str, source: &str) -> Option<String> {
        let mut bound = scan.mentions.iter().filter_map(|mention| match mention {
            Mention::Bound {
                mock,
                export: Some((of, export)),
            } if of == module && *export == self.class.name => Some(mock),
            _ => None,
        });
        let (Some(mock), None) = (bound.next(), bound.next()) else {
            return None;
        };
        let only_checked = scan.uses_of(mock).all(|how| match how {
            Use::Expected | Use::Bound => true,
            Use::Member(member) => member.starts_with("mock"),
            _ => false,
        });
        (only_checked
            && scan.uses_of(mock).filter(|how| **how == Use::Bound).count() == 1
            && scan.bound_once(mock)
            && is_mock_function(&ts_mask_literals_and_comments(source), mock))
        .then(|| mock.clone())
    }

    pub(super) fn credits(&self, payload: &TypeScriptMockPayload, test: &TypeScriptTest) -> bool {
        payload.kind == TypeScriptMockPayloadKind::CalledWith
            && string_content(payload.expected.trim()) == Some(self.literal.as_str())
            && spellings(&test.body_text, &self.literal) == 1
            && self.files.iter().any(|admitted| {
                if admitted.file != test.file {
                    return false;
                }
                if admitted.mock.as_ref() == Some(&payload.target) {
                    return admitted
                        .uses
                        .leave_the_value_out(test.line, Recorder::FileMock(&payload.target));
                }
                admitted.spied.as_ref().is_some_and(|target| {
                    spies_on(&test.body_text, &payload.target, target, &self.method)
                }) && other_uses(&test.body_text, &payload.target) == 1
                    && admitted
                        .uses
                        .leave_the_value_out(test.line, Recorder::Spy(&payload.target))
            })
    }
}

/// The class whose instance `receiver` holds, when the owner's module calls
/// the method once and hands neither the instance, the class nor the owner to
/// other code.
fn called_class(scan: &ModuleScan, receiver: &str, owner: &OwnerModule<'_>) -> Option<Export> {
    let mut made = scan.instances.iter().filter(|(name, _)| name == receiver);
    let (Some((_, class)), None) = (made.next(), made.next()) else {
        return None;
    };
    let only_calls = !scan.opaque
        && !scan.opaque_load
        && scan.mentions == [Mention::Other]
        && scan.bound_once(receiver)
        && scan.uses_of(receiver).all(|how| {
            matches!(how, Use::Member(member) if !["[]", "valueOf", "constructor", "__proto__"].contains(&member.as_str())) || *how == Use::Dependency
        })
        && scan.uses_of(class).eq([&Use::Constructed])
        && scan.bound_once(class)
        && scan.plain_functions.iter().any(|name| name == owner.name)
        && scan.bound_once(owner.name)
        && scan.hooks.iter().all(|hook| scan.bound_once(hook))
        && scan.uses_of(owner.name).all(|how| *how == Use::Exported);
    if !only_calls {
        return None;
    }
    scan.loads.iter().find_map(|load| {
        let (name, _) = load.names.iter().find(|(_, local)| local == class)?;
        (name != "*").then(|| Export {
            importer: owner.file.to_path_buf(),
            specifier: load.specifier.clone(),
            name: name.clone(),
            local: class.clone(),
        })
    })
}

/// Mentions of `mock` that neither check nor reset it: its declaration, or a
/// place that may call it.
fn other_uses(body: &str, mock: &str) -> usize {
    let masked = ts_mask_literals_and_comments(body);
    identifier_offsets(&masked, mock)
        .into_iter()
        .filter(|at| {
            let checked = masked[..*at].trim_end().ends_with("expect(");
            !checked && !masked[at + mock.len()..].starts_with(".mock")
        })
        .count()
}

/// The three parts of `receiver.method(argument)` as a whole line, with one
/// argument.
fn whole_method_call(line: &str) -> Option<(&str, &str, &str)> {
    let call = line.trim().trim_end_matches(';').trim_end();
    let masked = ts_mask_literals_and_comments(call);
    let open = masked.find('(')?;
    let (receiver, method) = call.get(..open)?.rsplit_once('.')?;
    let argument = call.get(open + 1..)?.strip_suffix(')')?;
    let code = masked.get(open + 1..masked.len().checked_sub(1)?)?;
    (is_name(receiver) && is_name(method) && !code.contains([',', '(', ')', '`', '{', '[']))
        .then_some((receiver, method, argument))
}

/// How often `text` holds `content` between two equal quotes.
fn spellings(text: &str, content: &str) -> usize {
    ['\'', '"', '`']
        .iter()
        .map(|quote| text.matches(&format!("{quote}{content}{quote}")).count())
        .sum()
}

fn string_content(literal: &str) -> Option<&str> {
    let quote = literal
        .chars()
        .next()
        .filter(|ch| matches!(ch, '\'' | '"'))?;
    let content = literal.strip_prefix(quote)?.strip_suffix(quote)?;
    (!content.contains(['\\', quote])).then_some(content)
}

fn is_name(text: &str) -> bool {
    text.starts_with(is_identifier_start) && text.chars().all(is_identifier_part)
}

fn is_path(text: &str) -> bool {
    text.split('.')
        .all(|part| is_name(part.trim_end_matches(['?', '!'])))
}

/// `const mock = vi.fn(..)` or `jest.fn(..)`, with or without type arguments.
fn is_mock_function(masked: &str, mock: &str) -> bool {
    identifier_offsets(masked, mock).into_iter().any(|at| {
        masked[..at].trim_end().ends_with("const")
            && masked[at + mock.len()..]
                .trim_start()
                .strip_prefix('=')
                .map(str::trim_start)
                .is_some_and(|made| {
                    ["vi.fn", "jest.fn"]
                        .iter()
                        .filter_map(|factory| made.strip_prefix(factory))
                        .any(|rest| rest.starts_with(['(', '<']))
                })
    })
}

/// `const mock = vi.spyOn(Devtools.prototype, 'method')` in the test body.
fn spies_on(body: &str, mock: &str, target: &str, method: &str) -> bool {
    let plain: String = body.split_whitespace().collect();
    let declared = format!("const{mock}=");
    is_name(mock)
        && plain.matches(&declared).count() == 1
        && plain.split_once(&declared).is_some_and(|(_, made)| {
            ["vi.spyOn(", "jest.spyOn("]
                .iter()
                .filter_map(|spy| made.strip_prefix(spy))
                .filter_map(|rest| rest.split_once(')'))
                .filter_map(|(arguments, _)| arguments.trim_end_matches(',').split_once(','))
                .any(|(spied, name)| spied == target && string_content(name) == Some(method))
        })
}
