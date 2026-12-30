<!-- section: Fixed -->
- A finished guided repair now says when `ripr check` still reads your change as a gap. The result could read `improved` for a test that passes before and after the change, such as `assert_eq!(f(0), 0)` for `a * 2` changed to `a * 3`. The repair brief also says which kind of input to choose when ripr has no assertion to suggest (#23045).
