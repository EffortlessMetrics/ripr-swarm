//! Parse one caller-reported `go test -json -count=1` stream. Only structured
//! test events establish execution. Output can contradict a claim, never prove it.
use serde::Deserialize;
use std::collections::BTreeMap;

const MAX_STREAM_BYTES: usize = 8 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "PascalCase")]
struct TestEvent {
    action: String,
    package: String,
    time: String,
    #[serde(default)]
    test: String,
    elapsed: Option<f64>,
    output: Option<String>,
    output_type: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Event {
    Test(TestEvent),
    Build {
        #[serde(rename = "Action")]
        action: String,
        #[serde(rename = "ImportPath")]
        _import_path: String,
        #[serde(rename = "Output")]
        _output: String,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Running,
    Paused,
    Continued,
    Passed,
    Skipped,
}

struct Run {
    phase: Phase,
    children: usize,
    leaf: bool,
}

impl Run {
    fn active(&self) -> bool {
        matches!(self.phase, Phase::Running | Phase::Continued)
    }
}

#[derive(Default)]
struct Stream {
    // The empty name is the package. Keep closed names to reject replays.
    runs: BTreeMap<String, Run>,
    package_output: String,
    passed_leaf: bool,
}

fn descendant(name: &str, parent: &str) -> bool {
    name.strip_prefix(parent)
        .is_some_and(|tail| tail.starts_with('/'))
}

fn timestamped(time: &str) -> bool {
    // Go emits RFC 3339 with seconds, a zone and up to nanosecond precision.
    (20..=35).contains(&time.len())
        && time.as_bytes().get(10) == Some(&b'T')
        && time.as_bytes().get(16) == Some(&b':')
        && time
            .parse::<toml::value::Datetime>()
            .is_ok_and(|date| date.offset.is_some())
}

impl Stream {
    fn observe(&mut self, event: Event, package: &str, selected: &str) -> Result<(), &'static str> {
        if self.runs.get("").is_some_and(|run| !run.active()) {
            return Err("event after package completion");
        }
        let event = match event {
            Event::Test(event) => event,
            Event::Build { action, .. } if action == "build-output" => return Ok(()),
            Event::Build { .. } => return Err("failed or unsupported build event"),
        };
        if event.package != package || !timestamped(&event.time) {
            return Err("wrong package or missing test timestamp");
        }
        let name = event.test;
        let package_event = name.is_empty();
        if !package_event
            && name != selected
            && !descendant(selected, &name)
            && !descendant(&name, selected)
        {
            return Err("test outside the requested path");
        }
        if event.action == "output" {
            if self.runs.get(&name).is_none_or(|run| !run.active())
                || event.elapsed.is_some()
                || !matches!(event.output_type.as_deref(), None | Some("frame"))
            {
                return Err("unattributed or erroneous test output");
            }
            let output = event.output.ok_or("missing output")?;
            if package_event {
                self.package_output.push_str(&output);
            }
            return Ok(());
        }
        if event.output.is_some()
            || event.output_type.is_some()
            || matches!(event.action.as_str(), "pass" | "skip") != event.elapsed.is_some()
            || event.elapsed.is_some_and(|seconds| seconds < 0.0)
        {
            return Err("inconsistent test event fields");
        }
        if event.action == "skip" && !descendant(&name, selected) {
            return Err("the requested test, its parent or package was skipped");
        }
        self.transition(name, &event.action)
    }

    fn transition(&mut self, name: String, action: &str) -> Result<(), &'static str> {
        let package = name.is_empty();
        let parent = name.rsplit_once('/').map_or("", |(parent, _)| parent);
        if !package && !self.runs.get(parent).is_some_and(Run::active) {
            return Err("absent or inactive parent");
        }
        if (package && action == "start") || (!package && action == "run") {
            if self.runs.contains_key(&name) {
                return Err("duplicate start");
            }
            if let Some(owner) = self.runs.get_mut(parent) {
                owner.leaf = false;
                owner.children += 1;
            }
            self.runs.insert(
                name,
                Run {
                    phase: Phase::Running,
                    children: 0,
                    leaf: true,
                },
            );
            return Ok(());
        }
        let run = self
            .runs
            .get_mut(&name)
            .ok_or("test or package never started")?;
        match action {
            "pause" if !package && run.phase == Phase::Running => run.phase = Phase::Paused,
            "cont" if !package && run.phase == Phase::Paused => run.phase = Phase::Continued,
            "pass" | "skip" if run.active() && run.children == 0 => {
                run.phase = if action == "pass" {
                    self.passed_leaf |= !package && run.leaf;
                    Phase::Passed
                } else {
                    Phase::Skipped
                };
                if !package {
                    let owner = self.runs.get_mut(parent).ok_or("missing parent")?;
                    owner.children -= 1;
                }
            }
            _ => return Err("failed, unsupported or contradictory test event"),
        }
        Ok(())
    }
}

pub(super) fn validate(events: &str, package: &str, selected: &str) -> Result<(), String> {
    if events.len() > MAX_STREAM_BYTES || package.is_empty() || selected.is_empty() {
        return Err("oversized Go result or absent test selection".into());
    }
    let mut stream = Stream::default();
    for (index, line) in events.lines().enumerate() {
        if index >= super::super::MAX_EVENTS {
            return Err("too many Go test events".into());
        }
        if !line.trim_start().starts_with('{') {
            return Err(format!("expected a Go event object on line {}", index + 1));
        }
        let event = serde_json::from_str(line)
            .map_err(|_| format!("invalid Go test event on line {}", index + 1))?;
        stream
            .observe(event, package, selected)
            .map_err(|reason| format!("Go test result line {}: {reason}", index + 1))?;
    }
    // Go can timestamp cached replays and split output across JSON lines.
    if [
        "(cached)",
        "[no tests to run]",
        "testing: warning: no tests to run",
        "panic: test timed out",
    ]
    .iter()
    .any(|marker| stream.package_output.contains(marker))
    {
        return Err("cached, empty or timed out Go test run".into());
    }
    // A passing parent with only skipped children is not positive evidence.
    if !stream.passed_leaf
        || !["", selected].iter().all(|name| {
            stream
                .runs
                .get(*name)
                .is_some_and(|run| run.phase == Phase::Passed)
        })
    {
        return Err("incomplete Go test result or missing selected test".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
