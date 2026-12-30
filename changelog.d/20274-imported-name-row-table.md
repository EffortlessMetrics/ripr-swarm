<!-- section: Fixed -->
- fix(rust): a value imported in a block is no longer judged by the rows of a loop elsewhere in the test that binds the same name: in `{ use k::x; assert_eq!(cut(x), 3); } for x in [0, 1] {}`, `cut(x)` is not folded at 0 and 1, so the change no longer reads `weakly_exposed` on their account. A read inside the loop body keeps the rows (#20274).
