#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::*;

/// The primed answers (one parallel parse per file) equal the lazy
/// reader's (two parses, a namespace scan per call) for every shape the
/// reader distinguishes (#10914).
#[test]
fn primed_star_answers_match_the_lazy_reader() {
    let sources: HashMap<PathBuf, &str> = [
        (
            "once.py",
            "def f():\n    pass\n\n\ndef g():\n    pass\n\n\ng = 1\n",
        ),
        (
            "listed.py",
            "__all__ = ['f']\n\n\ndef f():\n    pass\n\n\ndef g():\n    pass\n",
        ),
        (
            "unresolved.py",
            "__all__ = make()\n\n\ndef f():\n    pass\n",
        ),
        ("star.py", "from other import *\n\n\ndef f():\n    pass\n"),
        ("dynamic.py", "def f():\n    pass\n\n\nglobals()['g'] = f\n"),
        ("broken.py", "def (:\n"),
        ("two.py", "def f():\n    pass\n\n\ndef h():\n    pass\n"),
        (
            "branches.py",
            "if FLAG:\n    def f():\n        pass\nelse:\n    def f():\n        pass\n",
        ),
    ]
    .into_iter()
    .map(|(file, source)| (PathBuf::from(file), source))
    .collect();
    let source_of = |file: &Path| sources.get(file).copied();
    let asked: Vec<(PathBuf, &str)> = sources
        .keys()
        .chain(std::iter::once(&PathBuf::from("missing.py")))
        .flat_map(|file| ["f", "g"].map(|name| (file.clone(), name)))
        .collect();
    let fresh = || StarExports {
        source_of,
        declared: HashMap::new(),
        bodies: HashMap::new(),
        dynamic: HashMap::new(),
        primed: HashMap::new(),
        bound: HashMap::new(),
    };
    let mut lazy = fresh();
    let mut primed = fresh();
    primed.prime(
        asked.iter().map(|(file, name)| (file.as_path(), *name)),
        &|_| None,
    );
    assert_eq!(
        primed.primed.len(),
        sources.len(),
        "every readable file is primed"
    );
    let mut answers = Vec::new();
    for (file, name) in &asked {
        // Same order as the caller: `binds_once` only after `exports`.
        let lazy_exports = lazy.exports(file, name);
        let expected = (lazy_exports, lazy_exports && lazy.binds_once(file, name));
        let primed_exports = primed.exports(file, name);
        let actual = (
            primed_exports,
            primed_exports && primed.binds_once(file, name),
        );
        assert_eq!(actual, expected, "{} {name}", file.display());
        answers.push((file.display().to_string(), *name, actual));
    }
    // The shapes really differ, so equality is not vacuous.
    answers.sort();
    let distinct: HashSet<(bool, bool)> = answers.iter().map(|(_, _, answer)| *answer).collect();
    assert!(distinct.contains(&(true, true)), "{answers:?}");
    assert!(distinct.contains(&(true, false)), "{answers:?}");
    assert!(distinct.contains(&(false, false)), "{answers:?}");
    // Every primed answer came from the primed map: the lazy reader only
    // read the unreadable file's declaration, and parsed nothing.
    let missing_file = PathBuf::from("missing.py");
    let missing = vec![&missing_file];
    assert!(primed.bodies.is_empty(), "{:?}", primed.bodies.keys());
    assert_eq!(primed.declared.keys().collect::<Vec<_>>(), missing);
    // A name `__all__` excludes is not scanned while priming.
    let listed = primed.primed.get(Path::new("listed.py"));
    assert_eq!(
        listed.map(|facts| facts.binds_once.contains_key("g")),
        Some(false)
    );
    assert_eq!(
        listed.map(|facts| facts.binds_once.contains_key("f")),
        Some(true)
    );
    // A primed file asked about a name it was not primed for falls back
    // to the lazy reader instead of answering `false`.
    let two = Path::new("two.py");
    assert_eq!(primed.binds_once(two, "h"), lazy.binds_once(two, "h"));
    assert!(primed.binds_once(two, "h"), "`h` binds once in two.py");
    // Names a plain module imports are answered ahead whether `__all__` lists
    // them or not, and the answers are the lazy reader's (#20592).
    let mut bound = fresh();
    bound.prime_bound(asked.iter().map(|(file, name)| (file.as_path(), *name)));
    let mut seen = HashSet::new();
    for (file, name) in asked.iter().filter(|(file, _)| sources.contains_key(file)) {
        let answer = bound.binds_once(file, name);
        assert_eq!(
            answer,
            lazy.binds_once(file, name),
            "{} {name}",
            file.display()
        );
        seen.insert(answer);
    }
    assert_eq!(seen.len(), 2, "both answers occur");
    assert!(bound.bodies.is_empty(), "{:?}", bound.bodies.keys());
}
