use super::ChangedFile;

/// Reconstruct the old source side using the parsed diff's exact coordinates.
/// Refuse mismatched additions or unavailable old positions instead of borrowing
/// candidate-side syntax to classify a removed subject.
pub(crate) fn reconstruct_old_source(new_source: &str, changed: &ChangedFile) -> Option<String> {
    let lines = reconstruct_old_lines_with_origins(new_source, changed)?;
    let blank_end = lines.last().is_some_and(|(_, text)| text.is_empty());
    let mut source = lines
        .into_iter()
        .map(|(_, text)| text)
        .collect::<Vec<_>>()
        .join("\n");
    // An empty last line is a line only when a newline ends it. Without one,
    // a deleted blank line at the end of the file is on no line (#22410).
    if blank_end {
        source.push('\n');
    }
    Some(source)
}

/// [`reconstruct_old_source`] line by line, each old line tagged with the
/// new-side line number it is unchanged from (`None` for a removed line).
/// A caller maps a new-side span to its old-side counterpart through the
/// tags of its unchanged boundary lines (#14852).
pub(crate) fn reconstruct_old_lines_with_origins(
    new_source: &str,
    changed: &ChangedFile,
) -> Option<Vec<(Option<usize>, String)>> {
    let mut added = changed.added_lines.iter().collect::<Vec<_>>();
    added.sort_by_key(|line| line.line);
    let mut added = added.into_iter().peekable();
    let mut kept = Vec::new();
    for (index, text) in new_source.lines().enumerate() {
        if added.peek().is_some_and(|line| line.line == index + 1) {
            if added.next()?.text != text {
                return None;
            }
        } else {
            kept.push((Some(index + 1), text.to_string()));
        }
    }
    // An added line that repeats a number, or names no line of the source.
    if added.next().is_some() {
        return None;
    }
    let mut removed = changed.removed_lines.iter().collect::<Vec<_>>();
    removed.sort_by_key(|line| line.line);
    // One pass over both sides. Shifting the rest of the file for each changed
    // line made a large rewrite quadratic for every function in it (#17226).
    let mut kept = kept.into_iter();
    let mut lines = Vec::with_capacity(kept.len() + removed.len());
    for line in removed {
        let index = line.line.checked_sub(1)?;
        while lines.len() < index {
            lines.push(kept.next()?);
        }
        // `index` is the end, except for a repeated number.
        lines.insert(index, (None, line.text.clone()));
    }
    lines.extend(kept);
    Some(lines)
}

#[cfg(test)]
mod tests;
