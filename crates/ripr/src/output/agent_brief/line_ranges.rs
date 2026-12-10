//! A serialization profile only: never changes selection or drops locations.
use crate::agent::loop_commands::display_path;
use crate::app::agent_brief::AgentBriefLine;
use serde_json::{Value, json};

pub(super) fn render(lines: &[AgentBriefLine]) -> Value {
    let mut groups: Vec<(String, Vec<[usize; 2]>)> = Vec::new();
    for line in lines {
        let file = display_path(&line.file);
        if let Some((previous_file, ranges)) = groups.last_mut()
            && *previous_file == file
        {
            if let Some([_, end]) = ranges.last_mut()
                && end.checked_add(1) == Some(line.line)
            {
                *end = line.line;
            } else {
                ranges.push([line.line, line.line]);
            }
        } else {
            groups.push((file, vec![[line.line, line.line]]));
        }
    }
    Value::Array(
        groups
            .into_iter()
            .map(|(file, ranges)| json!({"file": file, "ranges": ranges}))
            .collect(),
    )
}

#[cfg(test)]
mod tests;
