//! Small readers for tool output: lcov line hits and cargo diagnostics.

use serde_json::Value;
use std::path::Path;

/// Every line with code, and whether it ran.
pub fn counts(lcov: &str, root: &Path) -> Vec<((String, usize), bool)> {
    let mut counts = Vec::new();
    let mut file = String::new();
    for line in lcov.lines() {
        if let Some(path) = line.strip_prefix("SF:") {
            let path = Path::new(path);
            file = path
                .strip_prefix(root)
                .unwrap_or(path)
                .display()
                .to_string();
        } else if let Some((line, count)) = line.strip_prefix("DA:").and_then(|d| d.split_once(','))
            && let Ok(line) = line.parse()
        {
            // A checksum may follow the count.
            let count = count.split(',').next().unwrap_or(count);
            counts.push(((file.clone(), line), count != "0"));
        }
    }
    counts
}

/// The blocks of `lines` (at most two lines apart) that hold no line of
/// `marked`.
pub fn unmarked_blocks(lines: &[usize], marked: &[usize]) -> Vec<usize> {
    let mut blocks: Vec<Vec<usize>> = Vec::new();
    for line in lines {
        match blocks.last_mut() {
            Some(block) if block.last().is_some_and(|last| *line <= last + 3) => block.push(*line),
            _ => blocks.push(vec![*line]),
        }
    }
    blocks.retain(|block| !block.iter().any(|line| marked.contains(line)));
    blocks.concat()
}

/// Files and lines of the errors in a failed build.
pub fn error_places(stream: &str) -> Vec<(String, usize)> {
    let messages = stream
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|m| m["reason"] == "compiler-message" && m["message"]["level"] == "error");
    let mut places = Vec::new();
    for message in messages {
        let spans = message["message"]["spans"].as_array().into_iter().flatten();
        for span in spans.filter(|span| span["is_primary"] == true) {
            let line = span["line_start"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok());
            if let (Some(file), Some(line)) = (span["file_name"].as_str(), line) {
                places.push((file.to_string(), line));
            }
        }
    }
    places
}

pub fn diagnostics(stream: &str) -> String {
    stream
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|message| message["reason"] == "compiler-message")
        .filter_map(|message| message["message"]["rendered"].as_str().map(str::to_string))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_counts_as_asked_about_when_one_line_of_it_was() {
        assert_eq!(unmarked_blocks(&[1, 2, 4, 20, 30, 33], &[4, 33]), [20]);
    }

    #[test]
    fn a_line_without_code_is_absent_and_an_unrun_one_is_false() {
        let lcov = "SF:/r/src/a.rs\nDA:1,0,abc\nDA:3,7\nend_of_record\n";
        let at = |line| ("src/a.rs".to_string(), line);
        let want = vec![(at(1), false), (at(3), true)];
        assert_eq!(counts(lcov, Path::new("/r")), want);
    }
}
