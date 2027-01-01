//! The two readings of the caller walk keep their bounds apart (#23809).

use super::*;

/// The reading that follows a lookup by name asks for files of its own. What
/// it reads takes nothing from the bound of the reading that runs first, so an
/// answer the first reading gave without the second is the answer it gives
/// with it.
#[test]
fn given_the_lookup_reading_at_its_file_bound_then_the_first_reading_still_reads() {
    let sources: HashMap<PathBuf, String> = (0..=MAX_MODULES)
        .map(|at| (PathBuf::from(format!("pkg/m{at}.py")), String::new()))
        .collect();
    let file = |at: usize| PathBuf::from(format!("pkg/m{at}.py"));
    let index = CallerReachIndex::new(&sources, &[]);

    index.by_text.set(true);
    for at in 0..MAX_MODULES {
        assert!(index.module(&file(at)).is_some(), "file {at}");
    }
    // Past its own bound the lookup reading reads nothing new, and still has
    // what it read.
    assert!(index.module(&file(MAX_MODULES)).is_none());
    assert!(index.module(&file(0)).is_some());

    index.by_text.set(false);
    assert!(index.module(&file(MAX_MODULES)).is_some());
    // The first reading has the same bound for itself.
    for at in 0..MAX_MODULES - 1 {
        assert!(index.module(&file(at)).is_some(), "file {at}");
    }
    assert!(index.module(&PathBuf::from("pkg/other.py")).is_none());
}
