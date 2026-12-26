use super::super::parse::parse_job_sink;
use super::*;

/// One gap asks for its changed comparison more than once, and for the old one
/// with the sides exchanged. Each of the two lines is parsed once.
#[test]
fn the_two_sides_of_a_changed_line_are_parsed_once_each() {
    let file = Path::new("src/kept-lines.ts");
    let (old, new) = ("  return age > 18;", "  return age >= 18;");
    let family = ProbeFamily::Predicate;
    let ask = || {
        let read = |old: &str, new: &str| {
            let (text, column) = changed_boundary(file, &family, Some(old), new);
            (text.into_owned(), column)
        };
        (
            read(old, new),
            read(new, old),
            typescript_changed_boundary_is_equality_negation(file, &family, Some(old), new),
        )
    };
    let (first, jobs) = parse_job_sink::count(ask);
    assert_eq!(jobs, 2);
    assert_eq!((first.0.0.as_str(), first.1.0.as_str()), (new, old));
    assert!(!first.2);
    let (again, jobs) = parse_job_sink::count(ask);
    assert_eq!((again, jobs), (first, 0));
}

/// The same text is another program in a file that can hold JSX, and a full
/// store forgets its oldest line instead of answering for a different one.
#[test]
fn a_kept_line_answers_only_for_its_own_file_and_text() {
    let line = "return <number>age > 18;";
    let comparisons =
        |file: &str, line: &str| read_line(Path::new(file), line).map(|read| read.sites.len());
    assert_eq!(comparisons("src/kind.ts", line), Some(1));
    assert_eq!(comparisons("src/kind.tsx", line), None);
    // A line that does not parse is kept too, as unread.
    let (unread, jobs) = parse_job_sink::count(|| comparisons("src/kind.tsx", line));
    assert_eq!((unread, jobs), (None, 0));

    for limit in 0..READ_LINES_KEPT {
        let line = format!("return age > {limit};");
        assert_eq!(comparisons("src/kind.ts", &line), Some(1));
    }
    let (read, jobs) = parse_job_sink::count(|| comparisons("src/kind.ts", line));
    assert_eq!((read, jobs), (Some(1), 1));
}
