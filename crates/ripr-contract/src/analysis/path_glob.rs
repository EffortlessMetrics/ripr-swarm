//! Shared `/`-separated path-glob matcher.
//!
//! One semantic owner for the glob dialect used by `path`-selector
//! suppressions (#1441) and Rust `generated_file_patterns`:
//!
//! - `**` as a whole segment matches zero or more `/`-separated segments;
//! - `*` matches any run of characters within one segment;
//! - `?` matches exactly one character within one segment;
//! - every other character matches itself (case-sensitive);
//! - empty and `.` segments are ignored on both sides.
//!
//! Both levels use the iterative single-backtrack-point wildcard algorithm.
//! Every non-wildcard token consumes exactly one unit (a character, or a
//! whole segment), so resuming from the most recent wildcard is complete and
//! the match runs in `O(pattern * subject)` steps per level instead of the
//! exponential time of naive recursive backtracking.

// Test-only observation of actual matcher state transitions. This excludes
// normalization/allocation and does not estimate elapsed time.
#[cfg(any(test, feature = "test-fixtures"))]
thread_local! {
    static MATCHER_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(any(test, feature = "test-fixtures"))]
fn count_matcher_step() {
    MATCHER_STEPS.with(|steps| {
        let before = steps.get();
        assert!(before < usize::MAX, "matcher step counter overflow");
        steps.set(before + 1);
    });
}

/// Matcher state transitions `work` performed on this thread.
#[cfg(any(test, feature = "test-fixtures"))]
pub fn matcher_steps(work: impl FnOnce()) -> usize {
    MATCHER_STEPS.with(|steps| {
        let before = steps.get();
        work();
        steps.get() - before
    })
}

/// Returns whether `path` matches the `/`-separated glob `pattern`.
pub fn path_glob_matches(pattern: &str, path: &str) -> bool {
    let pattern_segments: Vec<Vec<char>> = normalized_segments(pattern)
        .map(|segment| segment.chars().collect())
        .collect();
    let path_segments: Vec<Vec<char>> = normalized_segments(path)
        .map(|segment| segment.chars().collect())
        .collect();
    segments_match(&pattern_segments, &path_segments)
}

/// Returns whether one path segment (for example a file name) matches a
/// single-segment glob using `*` and `?`.
pub fn segment_glob_matches(pattern: &str, segment: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let segment: Vec<char> = segment.chars().collect();
    chars_match(&pattern, &segment)
}

fn normalized_segments(value: &str) -> impl Iterator<Item = &str> {
    value
        .split('/')
        .filter(|segment| !segment.is_empty() && *segment != ".")
}

fn segments_match(pattern: &[Vec<char>], path: &[Vec<char>]) -> bool {
    let is_double_star = |segment: &Vec<char>| segment.as_slice() == ['*', '*'];
    let mut pattern_index = 0;
    let mut path_index = 0;
    // (pattern index just after the latest `**`, path index it resumes at)
    let mut backtrack: Option<(usize, usize)> = None;
    while path_index < path.len() {
        #[cfg(any(test, feature = "test-fixtures"))]
        count_matcher_step();
        match pattern.get(pattern_index) {
            Some(segment) if is_double_star(segment) => {
                pattern_index += 1;
                backtrack = Some((pattern_index, path_index));
                continue;
            }
            Some(segment) if chars_match(segment, &path[path_index]) => {
                pattern_index += 1;
                path_index += 1;
                continue;
            }
            _ => {}
        }
        let Some((resume_pattern, resume_path)) = backtrack else {
            return false;
        };
        pattern_index = resume_pattern;
        path_index = resume_path + 1;
        backtrack = Some((resume_pattern, path_index));
    }
    pattern[pattern_index.min(pattern.len())..]
        .iter()
        .all(is_double_star)
}

fn chars_match(pattern: &[char], segment: &[char]) -> bool {
    let mut pattern_index = 0;
    let mut segment_index = 0;
    // (pattern index just after the latest `*`, segment index it resumes at)
    let mut backtrack: Option<(usize, usize)> = None;
    while let Some(&actual) = segment.get(segment_index) {
        #[cfg(any(test, feature = "test-fixtures"))]
        count_matcher_step();
        match pattern.get(pattern_index) {
            Some('*') => {
                pattern_index += 1;
                backtrack = Some((pattern_index, segment_index));
                continue;
            }
            Some(&expected) if expected == '?' || expected == actual => {
                pattern_index += 1;
                segment_index += 1;
                continue;
            }
            _ => {}
        }
        let Some((resume_pattern, resume_segment)) = backtrack else {
            return false;
        };
        pattern_index = resume_pattern;
        segment_index = resume_segment + 1;
        backtrack = Some((resume_pattern, segment_index));
    }
    pattern[pattern_index.min(pattern.len())..]
        .iter()
        .all(|token| *token == '*')
}

#[cfg(test)]
mod tests;
