#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! #11613: a test that never spells the method costs one text search. The
//! guard counts work, not time.
use super::super::method_replacement_guard::ENTRY_REPLACEMENT_SCANS;
use super::*;

const SOURCE: &str = "\
export class Model {
  private lines(): number { return this.count > 3 ? 3 : this.count; }
  constructor(private count: number) {}
  size(): number { return this.lines(); }
  name(): string { return 'm'; }
  static of(n: number): Model { return new Model(n); }
}
";

#[test]
fn a_test_that_never_spells_the_method_resolves_no_import() -> Result<(), String> {
    const OTHERS: usize = 12;
    let mut suite = String::from("import { Model } from '../src/model';\n");
    for i in 0..OTHERS {
        suite.push_str(&format!(
            "test('other {i}', () => {{ const m = new Model({i}); expect(m.name()).toBe('m'); }});\n"
        ));
    }
    let others = extract_tests(Path::new("tests/model.test.ts"), &suite);
    suite.push_str("test('size', () => { const m = new Model(5); expect(m.size()).toBe(3); });\n");
    let all = extract_tests(Path::new("tests/model.test.ts"), &suite);
    assert_eq!((others.len(), all.len()), (OTHERS, OTHERS + 1));
    let owners = extract_owners(Path::new("src/model.ts"), SOURCE);
    let owner = |name: &str| {
        owners
            .iter()
            .find(|owner| owner.name == name)
            .ok_or(format!("missing owner {name}"))
    };
    // `size` is called directly, `of` is static, and `lines` is reached only
    // through its caller `size`.
    let lines = owner("lines")?;
    assert!(!lines.module_entries.is_empty(), "premise: an entry path");
    let graph = ReExportIndex::empty();
    let work = |owner: &TypeScriptOwner, tests: &[TypeScriptTest]| {
        let before = (IMPORT_SOURCE_CHECKS.get(), ENTRY_REPLACEMENT_SCANS.get());
        let related = tests
            .iter()
            .filter(|test| {
                receiver_owner_call_relation(test, owner, None, None)
                    || class_method_owner_call_relation(test, owner, None, None)
                    || !reaching_module_entry_positions(
                        test,
                        owner,
                        &module_entry_stand_ins(owner),
                        &(0..owner.module_entries.len()).collect::<Vec<_>>(),
                        &graph,
                        None,
                        None,
                    )
                    .is_empty()
            })
            .count();
        (
            related,
            IMPORT_SOURCE_CHECKS.get() - before.0,
            ENTRY_REPLACEMENT_SCANS.get() - before.1,
        )
    };
    for name in ["size", "lines", "of"] {
        let (related, checks, scans) = work(owner(name)?, &others);
        assert_eq!((related, checks, scans), (0, 0, 0), "{name}");
    }
    // Control: the one test that calls `size` is still related, both to
    // `size` and through it to `lines`, and there the questions are asked.
    let (related, checks, _) = work(owner("size")?, &all);
    assert_eq!(related, 1);
    assert!(checks > 0);
    let (related, _, scans) = work(lines, &all);
    assert_eq!(related, 1);
    assert!(scans > 0);
    Ok(())
}
