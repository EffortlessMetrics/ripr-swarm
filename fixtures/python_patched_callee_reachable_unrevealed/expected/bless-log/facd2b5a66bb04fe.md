# Golden output change: python_patched_callee_reachable_unrevealed

Reason:
RIPR-SPEC-0088: pins eight reviewed wording changes; every other golden passes through the migration rules until a sweep: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731), no stub command when repair has no gap to start from (#19534), Hidden reasons printed whole (#20248), and the Next step as the Start here action line (#20589)

Command:
`cargo xtask goldens bless python_patched_callee_reachable_unrevealed --reason "..."`

Updated:
- `expected/human.txt`
- `expected/github.txt`
