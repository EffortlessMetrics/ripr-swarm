# RIPR-SPEC-0158: Bounded value transfer from exact test inputs

Status: proposed

Issue: #3295 (parent #3215; builds on #3294 / RIPR-SPEC-0157)

## Problem

After #3294 connects a changed binding to its predicate use, the #3215
equality-boundary shape still reports `missing discriminator end ==
start … observed end values: unknown` even when the related test's
exact inputs determine both operands (`input = "ab"`, `delim = 'x'` →
`end = 1`, `start = 1`). Without evaluating the short deterministic
chain that produces the operands, the analyzer cannot distinguish an
exercised boundary from a missing one.

## Behavior

- One typed value-transfer interface
  (`analysis/classify/value_transfer.rs`) evaluates a single-line `let`
  initializer over one related-test call row's exact input literals.
- An owner-call argument is an input row's literal only when nothing computes
  around it (#10484): the literal itself, behind `&`, `.to_string()`,
  `.to_owned()`, `.into()` or `String::from(..)`, or inside a constructor,
  variant, tuple, array or `vec![..]`. A literal inside a call, method call,
  generic call or macro (`std::env::var("WHO").unwrap_or_default()`,
  `make_name("Bob")`) is that call's operand, so the call contributes no row and
  a boundary that depends on it reads as the result of a call.
  Arithmetic over the test's own literal bindings is the number it computes, so
  it is a row (`score(base + 1)` after `let base = 9;`): the argument is only
  decimal literals and at least one binding, `+ - * / %` and parentheses, and every binding
  is declared by exactly one pattern in the test body (the `let`), which
  ends before the first place the argument is written, is not `mut`, is never
  assigned, and has a plain decimal initializer (a suffixed,
  separated, signed, fractional, text or computed initializer is not read).
  The shared evaluator folds it and fails closed on a leading sign, overflow,
  underflow, division by zero or a value at or above `i32::MAX`. A call,
  method, cast, macro, reference or bound that is not a literal binding
  keeps the argument unread. A binding that a `for` pattern, a closure
  parameter, an `if let` or a match arm reuses is a second pattern and is
  not folded.
  Two operands outside the test body fold when the test's own file pins them
  down: an upper-case `const` or `static` the file declares exactly once,
  with a plain decimal initializer, not `static mut`, not named by a `use`
  line and not declared again anywhere in the file (a second declaration in
  the test body counts), and a nullary helper call `name()` whose one
  declaration in the file is a free `fn name() -> <integer type> { <decimal
  literal> }` with no parameters, generics, qualifiers beyond visibility,
  statements or computed body, outside any `impl` or `trait` block, not named
  by a `use` line, and not rebound by a pattern in the test (a local
  closure). The declaration must be one the test can see: in the test's own
  module, or in its parent module when `use super::*` is the file's only glob
  import. A sibling module's item, an item inside another function, and a
  name that another glob import may bind instead keep the argument unread.
  The call is the helper's literal exactly as the literal would
  have been; a path, method or other qualified call, a call with arguments, a
  helper declared twice (a test-module copy that shadows the outer one), or
  a file the index does not hold keeps the argument unread. Both operands
  combine with literals and bindings under the same arithmetic rules.
- The value lattice is typed (`Str`, `Char`, `Bool`, `Index`, option
  forms, `CharSeq`); every exact result carries per-step provenance
  (operation family, receiver/argument rendering, chain depth) and the
  source inputs are retained on the observed-value fact text.
- Evaluated families: `find`/`rfind` (present, absent, empty,
  multibyte), `len`, `starts_with`/`ends_with`/`contains`,
  `strip_prefix`/`strip_suffix`, `chars().next()`/`next_back()`,
  `char::len_utf8`, `map_or` with a bounded default and the identity
  closure, `checked_add`/`checked_sub`, and bounded string slicing
  from exact indices. Exact integer arithmetic (`+ - * / %`, with
  precedence and parentheses, failing closed on a leading sign,
  overflow, underflow, division by zero, or an operand or result at or
  above `i32::MAX`),
  `split_whitespace().count()`, `chars().count()` and the text normalizers
  `trim`/`trim_start`/`trim_end`/`to_lowercase`/`to_uppercase` (#10838, so a
  trimmed local resolves to the value an equality compares) are credit-only
  families (#9637): a chain that
  uses one may close a boundary through an observed equality row but
  never names a missing input, so no row on the boundary leaves the
  stage unknown. A comparison operand that is itself such a chain over
  `&str`/`String`/integer owner parameters, same-file constants and
  literals resolves the same way, but only for ordering predicates
  (`<`, `<=`, `>`, `>=`): an `==` or `!=` guard never credits, because one
  on-boundary row cannot discriminate its neighbours. The one exception is
  an emptiness guard (#9619): the whole changed condition is the single
  comparison `text.len() == 0` or `text.len() != 0` over a `&str` or
  `String` parameter. It credits only when the related calls give the
  operand both an empty and a non-empty value, every related test that
  calls the owner holds only strong assertions (a conservative proxy: a
  weakly asserted call is not read as pinning the guard), and each row is
  readable; one unreadable row keeps the unknown reading. The credit covers
  the guard's negation, `== 1` and constant `true`/`false` mutants; it does
  not claim neighbours such as `len() < 2`, which need a one-character row.
  The credit is withheld when the empty and non-empty rows are shown to
  agree (#19477): for every pair of an empty row and a non-empty row, the
  two `assert_eq!` expected operands are both literals that normalise to one
  value however spelled (`'?'` and `'\u{3f}'`, `1`, `0x1` and `1u8`, `"a"`
  and `r"a"` or `r#"a"#`; string contents compare exactly; floats and a
  raw string holding a quote are not read). Agreement is read from the
  asserted values only, so it may also withhold rows whose fall-through
  branch would compute another value; the reading only withholds. The
  unknown then says the rows on both sides assert one expected value, rather
  than asking for inputs the tests already pass. A path,
  a constant, a local or a call is never shown equal, even in one identical
  spelling, because one spelling can hold two values. A table row's expected
  value is the cell of its constant column, read the same way. An expected
  value that is not such a literal or cannot be located (a macro other than
  `assert_eq!`, operands that do not split, the owner call on both sides or
  neither, an unreadable table) is not shown equal, so the rows that were
  credited stay credited unless they are shown to agree. Rows may come
  from direct calls or from the cells of a constant
  `for` table, where a whole string literal cell is an exact input
  for this guard alone; any other string-valued column stays unread.
  Rows on one side only, a literal other than `0`, a compound condition and
  a loop that can leave a row early keep the unknown reading. A remainder
  guard (#12771), the single comparison `text.len() % K == R` or `!= R` with
  a plain decimal modulus of 2 or more and a plain decimal remainder below
  it, credits on the same terms: some row's remainder is `R` and some row's
  is not, and the credit is withheld when the rows with remainder `R` and the
  rows without are shown to agree, read exactly as for the emptiness guard
  (#19477). The credit covers the guard's negation and constant
  `true`/`false` mutants; another modulus or remainder is a neighbour the
  rows do not
  separate. A length with arithmetic of its own (`(text.len() + 1) % 2`), a
  method chain before `.len()` and rows on one side only stay unknown. For
  both guards, only the owner call's own argument list is checked for a call
  that would hide the input: text after its closing parenthesis, such as the
  `Err(1)` an `assert_eq!` expects, is not an argument. An argument that
  indexes a value, opens a block or reads a tuple field (`&"a"[1..]`) selects
  part of what is written and is no row. The length may also be that of a
  byte view of the caller's literal: a parameter of the owner's one type
  parameter bound exactly `AsRef<[u8]>` when the only statement naming it
  before the guard is `let data = data.as_ref();`. A string literal row has
  its byte length; another bound, a `where` clause, a second statement, or
  an `AsRef` the file binds itself stays unknown. Three kinds of row are
  read, so that no call hides an input, and count for neither side: a smoke
  check on the owner call (`decode("6b").unwrap();`), tolerated beside
  strong assertions; a byte-string row (`decode(b"6b")`); and a row inside
  an assertion wrapped over several lines. The discriminator stage pairs an
  oracle only with a string or scalar input asserted on the call's own
  line, and a side it cannot pair would read as a gap, not as unknown. A
  plain `&[u8]` parameter takes only byte rows and stays unknown. An associated owner reads
  only rows spelled on its own type (`Vec::half(..)`, `<Vec<u8> as
  Half>::half(..)`); a row spelled on a bracketed, tuple or reference type
  is another method's and is dropped, and any other spelling, another
  `impl` of the method on a type with the same leading name, or a test file
  other than the owner's that binds the type name keeps the unknown
  reading. Integer owner
  parameters must be 32 bits or wider (`u32`, `i32`, `u64`, `i64`,
  `u128`, `i128`, `usize`, `isize`); `u8`/`i8`/`u16`/`i16` stay unknown.
  A computed or call-result argument, a generic or slice receiver and a
  rebound parameter stay unknown, and a local initializer that reads a
  parameter that is rebound, assigned, `mut`, or bound by `for`/`if let`/
  `while let`/`match`/closure earlier (`let x = x + 10;`) is unresolved.
  The rebinding scan is token-level and fail-closed (#9774): the name as a
  whole token in the pattern of any earlier `let` (plain, destructuring
  `let (n, _)`/`let Foo { n, .. }`/`let &n`, `let Some(n) = .. else {..}`,
  `if let`, `while let`, or on the declaration's own line), in a `for`
  pattern, in any closure parameter list (`|(n, m)|`, `|&n|`), or in a
  `match` arm pattern region (even when the `=>` is on another line), or in a
  nested block's `let`, counts as a rebinding. Over-declining is accepted. A direct
  closed-form operand is known only when every related call row
  evaluates it; a computed local keeps its existing any-row semantics
  (#3295), where one evaluable row suffices. The difference is
  deliberate: the direct form is new and fails closed on a row that may
  sit on the other side. A local initializer retains the declared types of
  owner parameters it reads: bounded arithmetic uses the same wide-integer
  gate, and `checked_add`/`checked_sub` over integer parameters require
  `usize`. A different integer width or signedness, or an unknown type,
  stays unresolved instead of borrowing `usize` overflow semantics. String
  lengths and char-derived indices keep their intrinsic `usize` semantics.
  A same-file type alias, import rename or unresolved glob that can shadow
  an intrinsic type spelling refuses integer evaluation in both direct
  expressions and local initializers, including raw identifier spellings.
  The root spellings (`std`, `core`, `alloc`) are refused by a
  workspace-global pre-check: admission fails whenever any indexed file
  aliases or renames a root, not only the owner's file, while every other
  intrinsic spelling stays scoped to the owner's file. That broader
  over-refusal is fail-closed and deliberate; narrowing it to the owner's
  file rides the recorded optimization follow-up rather than this repair.
  Type parameters of the owner and its enclosing impl/trait also refuse
  intrinsic identity; unrelated functions' generic parameters do not bind
  that owner. A missing or ambiguous owner context remains unresolved.
  Generic declarations inside an owner do not escape into its signature.
  A nested function's forbidden reference to an outer generic stays unresolved;
  the absence of legal capture does not establish primitive identity.
  Both forms share the intrinsic-identity admission; their operation-family
  limits remain distinct. Literal-only expressions do not require unused
  parameter types to be resolved. Alias resolution is not inferred from a name.
  A directly compared owner parameter also constrains unsuffixed arithmetic:
  `let k = ((if flag { 255 } else { 0 }) + 1) / 2; k <= bound` is not a
  wide-integer computation when `bound: u8`. Local and direct forms retain
  that declared counterpart constraint even for literal-only initializers.
  Narrow or unresolved counterpart identities refuse arithmetic credit;
  genuine wide counterparts and unrelated unused narrow parameters retain
  their existing support. A live comparison local retains its initializer's
  declared parameter constraints; unsupported declarations or rebound inputs
  cannot borrow a stale wide parameter type. This does not infer typed constants, annotations,
  helper return types or arbitrary Rust result types.
  Raw or Unicode value names remain unresolved where existing plain-identifier
  liveness evidence cannot certify the comparison constraint.
  Explicit numeric suffixes on the counterpart retain their intrinsic limits:
  narrow suffixes refuse arithmetic, wide suffixes preserve bounded arithmetic,
  and checked integer methods still require usize semantics.
- `map_or` evaluates its default once before selecting `Some` or `None`.
  A refused default (including division by zero or an unsupported call)
  leaves either arm unresolved. An evaluated default contributes its
  provenance on both arms, even when the identity closure supplies the
  selected value. This does not add any evaluated operation families.
  Receiver and default failures precede closure-shape refusal, matching
  their evaluation order; arbitrary closures and opaque defaults stay
  unsupported.
- Failure modes are typed and named: `Unsupported` names the earliest
  edge (unknown method family, non-identity closure, `map_or_else`,
  dynamic non-input identifier, over-limit chain/literal);
  `InvalidBoundary` names a non-boundary slice index. A `None` option
  arm is consumed inside the chain by `map_or`'s default, so a bare
  not-applicable never escapes. Nothing becomes exact from token
  resemblance, an oracle expectation, or a runtime result.
- Wiring: a comparison operand resolves exactly when it is a parameter
  (the row literal) or a local binding whose live span (verified with
  the #3294 relation) covers the predicate line. Exact equality under
  any row observes the boundary: the missing-discriminator fact
  disappears, `end == start` joins the observed values, and the
  infection stage can reach `yes` at the changed boundary. When the
  evaluator refuses the chain, the operand stays unresolved: since
  #6674 the boundary reads `infection_unknown` with `Changed boundary
  input is unresolved` (RIPR-SPEC-0001) instead of a missing
  `end == start` discriminator with `observed end values: unknown`.
- Char literals in test-call arguments are extracted as exact inputs
  (lifetimes are not).
- Compound predicate boundary (#9637): comparison binds tighter than `&&`
  and `||`, so the equality-boundary reading of a predicate with a top-level
  connective uses only its one comparison operand, never the whole text
  split at the first comparison operator. `s.starts_with('-') && s.len() > 1`
  reads `s.len()` against `1`, not `s.starts_with('-') && s.len()`, which no
  input can equal. The connective scan skips brackets and string and char
  literals. A quoted operator (`s.starts_with('>')`) is not a comparison,
  and whitespace inside a literal stays significant when the pre-edit
  operand is compared. Two or more comparison operands, an operand the pre-edit text
  already holds unchanged (`x > 1 && a` to `x > 1 && b`), an empty operand
  (including a continuation line that starts with `&&` or `||`), a block
  comment, or text the scan cannot balance, with or without a connective,
  give no boundary reading, so the stage falls back to its existing unknown
  or connective-change reason. One two-comparison shape is read (#14726): a
  bare equality `x == A` edited to `x == A || x == B` (either order), where
  the pre-edit text is that one comparison kept verbatim, the connective is a
  single top-level `||`, the added operand is a bare `==` on the same left
  side, and `A` and `B` are literals of different value. The reading is the
  added `x == B`: an input equal to `B` makes it true and the kept `x == A`
  false, so the predicate flips. An added `&&` conjunct, a third operand, a
  `!=` or ordered comparison, another left side, a left side that is not a
  plain place path (`it.next()`, `xs[i]`), a non-literal side, an escaped
  literal (`"\x41"`), or a second literal equal in value to the first (`5`
  and `05`) keeps no reading.
  A `//` line comment ends the scanned text.
  A test input that equals a literal of the predicate counts only for the
  operands the edit changed (#21176): after `c == 'a' && n >= 5` becomes
  `c == 'a' && n > 5`, the input `'a'` is no boundary input and `5` is. Where
  one equality replaced another, the old value counts too. Where a limit moved
  (`n > 5` to `n > 7`), an input at which the two limits give different
  answers counts instead (`6` and `7`). The whole predicate's literals still
  count when the pre-edit text is unknown, when the number of operands
  differs, or when no changed operand spells a literal. When the edit changed
  the compared field or method result itself (`p.b > 5` to `p.a > 5`), an
  input at the boundary counts only if ripr reads a test call at which the two
  comparisons differ, with both values spelled or held in a local that one
  immutable `let` binds to an integer (#21230). Otherwise the finding is
  `infection_unknown`.
  A balanced predicate with no top-level connective and no block comment is
  read whole, as before. A
  single-comparison compound is newly readable, so a test input at that
  comparison's boundary can be observed there. Masking by a sibling operand
  stays with propagation: the predicate finding of `label == "beta" && on`
  called only with `on = false` reads `propagation_unknown`, not `exposed`.
  For a whole returned Boolean chain consisting of one changed comparison
  and one unchanged Boolean parameter, a direct assertion can witness a
  difference only when the old and new results differ for that same call.
  A masking or unreadable gate supplies no such witness. A spelling-only
  operand reversal (such as `level >= 3` to `3 <= level`) keeps the existing
  comparison-pin reading when the asserted call opens the gate. Constant
  test tables use the arguments from the same row (#14709).
  A comparison joined by `&&` only to bare bool owner parameters
  (`order_cents >= FREE_OVER_CENTS && !express`) is read by the guarded
  boundary rule in RIPR-SPEC-0001 (#13037) instead: only a row that holds
  every guard sits on its boundary, and a guarded shape that rule declines
  gets no boundary reading here.
  The Rust canonical gap discriminator reads the same single comparison
  (#14719), so `a && s.len() > 1` mints `s.len==1`; every other predicate
  shape keeps the whole-line discriminator it minted before.
- For a file-level function on an immutable `&str` and `usize`, a renamed
  closure parameter in `text.chars().next().map_or(0, |c| c.len_utf8())`
  preserves the byte width of the first Unicode scalar (zero for empty input).
  The owner must bind only this value and return its equality with the width
  parameter. Every admitted call must be a direct assertion on string and
  decimal literals. The assertions must pin zero on empty input, equality at
  two different nonzero widths, and an unequal row. One width cannot tell the
  measure from a constant; equal rows alone cannot tell the equality from
  `true`. The rows do not have to tell the leading width from the whole
  string length, or bound the equality from both sides. This case
  uses the closed literal-row and owner checks below. A different closure,
  default, receiver, old initializer or unreadable row keeps the refusal.
- Literal byte-length boundary (#9637): diff analysis also reads one closed
  owner shape, `fn f(text: &str, width: usize) -> bool { let end =
  text.as_bytes().len(); end <= width }`, with immutable parameters and local,
  no other statement, attributes or generic parameters, and established
  primitive type names. Parameter and local names are read from the AST.
  Every admitted direct call has two whole literals: a Rust string decoded
  by the parser and a plain decimal `usize` input. At most 64 call rows and
  512 source bytes per string literal are read. Other expressions, aliases,
  explicit hidden references and unresolved owner or primitive bindings keep the ordinary
  unknown reading. The existing owner-reference counter must account for
  exactly the declaration and admitted literal call sites in the owner file
  and every indexed file the native free-function reach scan marks as
  explicitly naming the owner. Function references, aliases and owner-naming
  macros in any indexed source cannot hide another explicit input. External
  or macro-derived documentation refuses the witness globally, and primitive
  shadow checks still cover every indexed file. The counter's closed source
  grammar permits only `use super::*` imports in owner-referencing files, so
  even a direct `std::primitive::usize` import there is unsupported. This
  inherits the native free-function reach limits around generated identifiers
  and calls; it does not establish universal macro-expansion completeness.
  This is a diff-only refinement; the general evaluator,
  repo-seam/test-grip path and persistent fact/classification generations are
  unchanged.
  Each typed row retains its test identity, owner identity and exact source
  call range. An equality between that row's UTF-8 byte length and its width
  establishes infection. Credit also requires the existing admitted
  owner-return pin on that same source call; another row, same-line call,
  assertion message or foreign owner cannot supply it. A row is admitted only
  when its call is a direct statement of a test body that has no branch, loop,
  closure, `?` or early exit, so an assertion under `if false` supplies none.
  A call to the right of `||` or `&&` in its own statement is short-circuited
  and supplies none (`assert!(true || !f(..))`).
  The edit's old initializer must be the plain `text.len()`, the known no-op
  rewrite; any other old spelling is not assumed equivalent and gets no row.
  The owner AST
  establishes the comparison as the returned value, supplied to the existing
  propagation authority as an owner-bound return sink. Derived local values
  are rendered as assignment facts; rendered `==` text grants no authority.
  No new missing-input gap is inferred from distant or unsupported inputs.
  The changed-binding causal relation remains visible. Its syntax-only
  unresolved-value disclosure is omitted after the actual infection stage
  establishes the operand from input evidence; unknown operands retain it.
- Flag-selected locals (#9276): `if flag { A } else { B }` and
  `if !flag { A } else { B }` evaluate to the arm an exact boolean input
  selects, and the other arm is never read. A local's initializer may
  name same-file constants (`let unit = if si { KIB } else { KB };`);
  each joins the row's exact inputs only when its file declares it once
  with a plain decimal value, so an imported, duplicated or opaque
  constant leaves the name unresolved. Two plain decimal integers
  compare by digits, so a test's `1_024` meets the evaluated `1024`. The
  flag and every constant the initializer names must not be rebound in
  the owner (`let si = !si;`, a local `KB`, an assignment or `mut`
  binding); a rebound name leaves the local unresolved. A flag the
  owner mentions anywhere before the initializer (a `for si in ..`, an
  `if let Some(si)`, a closure or match-arm binding) is declined too, as
  scope is not tracked, and a constant the file also imports with `use`
  is never read from a same-named declaration. Braces inside char and
  string literals do not end an arm.

- Method hop (#9329): a helper chain may cross one receiver call
  `<ident>.<method>(args)` into a unique inherent method taking `self` or
  `&self` (never `&mut self`, which may change the field first), when `<ident>` is a parameter of the calling
  function declared exactly `Type`, `&Type` or `&mut Type` for the
  method's own plain single-segment `Type`, never rebound, with exactly
  one call site, and the file does not `use`-import `Type`. The hop
  carries its receiver separately (`HelperHop::receiver`); its positional
  `arguments` exclude it, so the argument-binding consumers stay correct,
  and the single-hop ledger and field-projection consumers decline a
  method hop. A `#[cfg(test)]` helper that makes the receiver call is the
  one evidence-role function kept as the chain's entry, because tests call
  it with the receiver's value. For a free-function callee, a caller whose
  only mentions of the name are receiver calls (`expected.to_string()`)
  is not counted as a caller: a method call never resolves to a free
  function.
- Multi-caller owner (#9329): an owner with several direct callers binds per
  caller. Each caller is resolved on its own, and the chain is the one
  caller a related test reaches (a test calls the caller or a hop above it
  by name). A caller no test reaches contributes nothing. The chain
  declines, naming the multi-caller edge, when no caller is reached, when a
  test calls the owner itself, or when the owner has more than eight
  callers; a reached caller whose hop does not bind carries its own stop.
  When tests reach two or more callers (#21668), the owner runs whichever one
  a test enters through, so the first reached caller in source order stands
  for reach alone: its hop binds no argument and forwards no result. That holds
  only when every reached caller is production code; beside a reached test
  helper the chain declines. A reached
  caller whose own call is not followed does not hide the others (#21212). The
  binding is per chain, not per test, so values through a second reached caller
  are a deliberate limit.
- Associated functions by type name (#21301). A production caller that spells
  every call of the changed function as `Self::name(..)` in an `impl` of its
  type, or as `Type::name(..)`, is its caller when the function is the one
  inherent associated function of that name on the type and no trait function
  shares the name. So is one whose every call of a changed inherent method is
  a receiver call, one of them on a value the caller builds as the method's
  type (`let mut parser = Self::new(text); parser.run()`), read as a test's
  receiver is. One of the calls must sit outside every `cfg` and outside every
  `cfg!` branch and every closure or `async` block that a `let` or an assignment
  stores or the caller hands back. A method that a trait may take first
  (`Iterator::count` by value) is not followed. These hops carry reach only. A test enters a chain at an
  associated function by calling `Type::name(..)`, through any import that
  takes the type from the workspace: a path or a glob from `crate`, `super`,
  `self`, a module the file declares or a workspace library, or the file that
  declares it. In both places the workspace must declare exactly one type of the
  name (for library code, not counting `tests/`, `examples/` and `benches/`),
  and no package left out of the index may declare it. An import from another crate, a renamed
  import, a type parameter or a local item of the name, a type hidden by a
  test module, and a glob from another crate with no other source for the
  name all refuse. So does a prelude name (`String`, `Vec`, `Option`, `Result`,
  `Box`), since a module that does not take the file's type gets the standard
  one. It is read only when the file declares the type at its root, or imports
  it there by name with no `cfg`, and every inline module that writes the name has `use super::*;`.
  A re-export under another name, an `include!`d file or a macro can still give
  the name to another type, so a link made by the type's name alone lends reach
  and never credit: a finding that would read `exposed` only through it reads
  `propagation_unknown`. An import by path that leads to the entry's own
  declaration (#5334) keeps its credit, also beside a test linked by the name.
- Beside a test that calls the owner itself, none of the links this section adds
  lends credit (#21212). The rules on what a caller hands back do not apply
  beside a direct call, so an exact assertion on the caller's result could stand
  for the owner's although an earlier exit produced it. Such a finding is read
  again without the added links, and that reading is reported. The added links
  are a caller that spells or builds the owner's type,
  an entry read by its type's name, a macro-written test, a test file with an
  unrelated crate import, and a narrowed index. They take no credit away either:
  a finding that reads `exposed` without them stays `exposed`.
- What does not cut a chain: an import `use crate::m::other;` in the test's
  library file that does not bind the entry's name (#21285); an entry call
  written in the body of a macro-generated test, when that body declares no
  item of its own (#21286); and, in a mode that indexes only the changed
  package and its dependents, a workspace package left out of the index
  whose Rust sources spell none of the chain's names (#21287). A package
  whose sources cannot be listed or read may declare any name, so it still
  cuts the chain, and so does one with an `include!` or a macro that declares
  a name it is given. Such a chain lends reach and never credit either.
- A gap such a chain does not withdraw (#21212). When a macro writes every
  test that reaches the owner through the chain, when none of those tests
  asserts anything, or when the index holds only the changed packages, the
  abstentions for an unread chain argument and for a
  caller that does not forward the owner's result do not apply. The finding
  keeps the infection reading it had without the chain, and its propagation
  reads `weak`, so it is `weakly_exposed` or `reachable_unrevealed` and never
  `exposed`. An abstention that rests on anything else still stands. Behind
  any other newly followed chain the abstentions apply as they do behind a
  chain ripr followed before, so a gap reported there can read
  `infection_unknown` or `propagation_unknown`. So can a changed comparison
  whose operand ripr cannot compute from the chain's inputs, in every case.
- Asserting entry (#9329): a method hop does not forward the owner's result
  by the tail rule, but its top hop may be a `#[cfg(test)]` helper whose
  whole body is one `assert_eq!`/`assert_ne!` with one operand exactly the
  receiver call (`b.to_string_as(si)`, the hop's own arguments) and an
  other operand that names neither the receiver, the method nor a direct
  call of the owner, over hops below it that each tail-forward the call
  and each call the indexed workspace function they name: the callee is
  the one workspace function of that name, and the hop's file neither
  imports nor macro-defines another item of the name and its body does not
  rebind it (a method calling an imported `std::cmp::min` is not a caller
  of a changed local `min`)
  (`helper_transfer::asserting_method_entry`). Propagation then counts the
  chain as forwarding, and the same-test pairing
  (`boundary_pairing::entry_loan_pairs_boundary_call`) pairs the helper's
  discriminating assertion with the transferred `==` row on the line of an
  eager call to the helper, recomputed from that test alone, when that
  call is the helper's only call on the line apart from calls inside its
  own arguments. A dropped, let-bound, transformed or shadowed result, a
  second statement, or a transforming method declines and keeps the
  abstention. A free-function owner's name on a receiver call
  (`expected.to_string()`) is not a call of the owner when judging whether
  the expected side is computed through it.
- Receiver values (#9329): the entry hop's receiver parameter gets one
  extra row cell, the canonical string `Type(<v0>,<v1>..)`, built only from
  `Type(<integer literals>)` for a tuple struct declared exactly once in
  the workspace (text based, file top level, non-generic, integer fields,
  no `enum`/`type`/`fn`/`use` or macro-generated item of the same name), or
  `Type::ctor(<integer literals>)` for a unique `const fn` in an inherent
  `impl Type` whose whole body is one tail expression `Type(<expr>)` or
  `Self(<expr>)`, each `<expr>` a product of constructor parameters,
  literals and same-file integer constants declared once, not rebound and
  not imported, evaluated exactly and checked against the field type
  (`value_transfer::evaluate_integer_product`; an overflow declines). A
  leading `&` or `&mut` on the argument is the same value. Any other
  argument shape yields no cell, and the hop binding then withdraws every
  row. The method hop hands its callee the cell as the pseudo-parameter
  `self`, readable only as `self.<index>` for an index in range; the cell
  is never an owner parameter value, never copied through a plain
  argument, and never compared against a boundary.
- A `mut` parameter is the compared operand like any other parameter (#10306)
  only while the caller's value is what the comparison reads: it is never
  written, or every write (`n = ..`, `n op= ..`, `&mut n`, a method that may
  mutate it, a macro that names it) comes after the comparison's `if`
  condition or sits in the `then` block of an earlier arm of the same
  `if` / `else if` chain, with no loop, closure or second binding of the name
  in the function. Any other shape keeps the boundary operand unresolved
  (`infection_unknown`).

### Bounded string-parse fold (#12771)

An owner-call argument that is one whole call `helper("DIGITS")` reads as the
integer the file's parse helper turns the literal into, exactly as the integer
literal would have been, when every condition below holds. Anything else keeps
the argument unread, so the boundary operand stays `infection_unknown`:

- the argument is the helper name and one string literal of ASCII decimal digits
  and nothing more: no sign, space, separator, escape, raw string, extra argument,
  path, method or arithmetic around the call;
- `helper` is declared exactly once in the test's own file, as a free function the
  test can see (the module rule of the constant and nullary helper above): not
  imported, not generic, not in an `impl` or `trait` block, no attribute, no
  `async`/`const`/`unsafe`/`extern` qualifier, the test body binds no such name,
  and no second `fn helper` exists anywhere in the file (a copy in a sibling
  module or a nested `fn` makes the name ambiguous and refuses);
- the function has exactly one `&str` parameter and a builtin integer return type
  and its body is nothing but `param.parse().unwrap()`,
  `param.parse::<T>().unwrap()` or the same with `.expect("..")`, `T` being the
  return type. A `Result` or `Option` result, `trim`/`split`/`strip_*`, a default
  through `unwrap_or`, a cast or arithmetic, a struct result or any second
  statement refuses;
- the parsed value fits the return type and stays below the evaluator's
  `i32::MAX` bound; a literal the `unwrap` would panic on refuses.

The step budget is this fixed shape: one parse, no loop, no recursion, no call
into another function. The fold feeds the same owner row an integer literal
would, so the existing boundary rules still decide the verdict: a row on each
side without an equality row reads `weakly_exposed`, never credit. It resolves
the helper in the test's own file only; a parser declared in another file or in
the owner's crate, or one that returns a struct, is not read here.

### Literal-only integer folding for observation (#10479)

A changed `return_value` expression made only of plain decimal literals, `+ - * / %`
and parentheses (`8 * 100`, `(2 + 2) * 200`) folds, through the same exact integer
arithmetic, to its value. That value is one more owner-scoped digit token of the
probe, so an exact-value assertion bound to the owner's result and carrying the
folded literal confirms observation, as a bare unrewritten literal of three or more
digits already does. A one- or two-digit value is no token in either spelling
(`40 + 2` and `42` both stay unconfirmed), so a short folded value never matches
an assertion that merely mentions its digits. A wrong expected value (`801`), a result at or above the arithmetic bound, an
overflow, an underflow, a division by zero, and any name, suffix, sign,
underscore, string or method call leave the expression unfolded and the
assertion unconfirmed. The fold adds no reach and no new family: a test that
only reaches the owner without a bound exact assertion stays below `exposed`.

### Receiver-field boundary at the direct owner call (#17810)

An inherent method taking only `self` or `&self` whose whole body is one
comparison of a tuple field against a plain decimal literal
(`fn is_zero(&self) -> bool { self.0 == 0 }`) has no argument row: its input is
the receiver. A related test's owner call on a line whose every owner receiver is
an own-type constructor the receiver-value reader above evaluates
(`ByteSize::b(0).is_zero()`, `ByteSize(0).is_zero()`) records a boundary `==`
fact only when the stored field equals the boundary exactly, so `kib(1)`
(stores 1024) and `b(1)` credit nothing for a `0` boundary. Same-test pairing
admits the zero-argument owner call only for a fact that carries this reader's
provenance on the assertion's own line. A receiver the reader cannot evaluate (a
binding, a field, a chained call) refuses the whole line, and an owner with any
statement besides the comparison reads nothing
(`analysis/classify/activation/receiver_boundary.rs`).

The comparison may also be relational, and its other operand may be a constant
(#9637). `self.0 >= KIB` with `pub const KIB: u64 = 1_024;` reads the boundary
`1024` through the shared named-constant lookup: the owner's own file declares
the constant exactly once with a plain integer value. A computed or suffixed
initializer, an offset (`KIB - 1`), a second declaration, and a constant from
another file give no boundary. A receiver that stores the boundary separates
two versions of the comparison only when exactly one of them holds at equality
(`>` against `>=`, `<` against `<=`, `==` against `!=`). So a relational
comparison is read only when the pre-edit text is the same two operands under
an operator that answers differently at equality; `>` to `<`, `>=` to `<=`, a
moved constant and a new line record nothing. An equality whose known old form
also held at equality (`>=` to `==`) records nothing either. Receivers beside
the boundary (`b(1023)`, `b(2048)`) never credit it.

The receiver may be written in another file of the workspace, such as an
integration test under `tests/` (#19131). The receiver-value reader treats any
`use` of the type's name as a possible second meaning and declines. At a direct
owner call the owner-pin receiver reader has already established, in that test's
file, that the receiver's type is the workspace declaration: it refuses a
foreign import, a rename, an alias and a same-named item in the test's module
chain. So that one file's own import does not decline the read. An import in any
other file, and a second declaration of the name anywhere, still do.

#### Named fields, `let` receivers and parameter operands (#20375)

The same whole-body comparison is read in three more spellings, always against
the pre-edit comparison of the same two operands:

- The field may be a named one, `self.limit`. The struct is declared at top
  level in the owner's own file, without generics, and is the only item of its
  name in the workspace. The field has a builtin integer type. The receiver is
  a literal of the struct, or a call of the type's only inherent function of
  that name whose whole body is such a literal, `Self { limit, used: 0 }`. The
  field is given an integer literal or a constructor parameter. Every other
  field and argument is a literal, `None`, a parameter or a name the test binds
  once to a literal, so building the receiver cannot panic. A `..base`, a
  computed or clamped field, a statement in the constructor, and an attribute
  that could rewrite or drop the item (`cfg`, an attribute macro) decline.
- The receiver may be a name that the test's own block binds once, with
  `let quota = Quota::new(10);`. A `mut` binding, a second binding of the name
  (an import in an inner block that mentions it may be one), a pattern, and an
  attribute on the statement decline.
- The other operand may be one of the owner's integer parameters,
  `n > self.limit`. The call's argument at that position is the boundary. Every
  argument of the call is an integer literal, or a name the test binds once to
  one. The receiver may be borrowed with `&`, not with `&mut`.

The call may share its name with methods of other types (#23400): the receiver
says which one runs. The owner must then be the one inherent method of the name
on its type, and no trait may have a method of that name, neither in the index
nor in a file that a narrowed index leaves out. A glob import inside the test
keeps the name unread too, because it may bring in another type of that name.

A macro that declares an item under a name it is given (`struct $name`,
`fn $name`) puts only the names that stand in a macro call in doubt (#23414).

A left-out file that cannot be read for names may declare such a trait. It does
not count where the test's file cannot import it (#23425): every `use` there
names a type or function of the index or something of the standard library, or is
`super::*` of an inline module, and no macro call stands where items may.

The stored value and the boundary are the ones the new code has. So a row (the
tuple-field ones above included) is read only when the old text of the owner's
file, rebuilt from the diff, gives the test the same receiver and the same
constants. The two syntax trees must agree on:

- the owner's signature and the items around it, with one comparison as the
  whole body on both sides;
- every declaration of a name in play: a constant, type, macro or module. The
  names in play are those the owner, the struct and the constructors the test
  names use, and those that such a type, import, macro or module uses in turn;
- every method called like the owner or such a constructor, in an `impl` for the
  type or in a trait;
- every import that mentions a name in play, every glob import from outside the
  standard library, every item macro call, every macro call in a constant or
  static outside a function's body, and every `impl` for the type of a trait that
  may have a method called like the owner. Two kinds of trait may not: a common
  standard one, spelled with its path, imported by name, or bare where no other
  glob import reaches; and one spelled as the workspace's own (`crate`, `self`,
  `super` or a module of the file), when no workspace trait of that name has
  such a method and no file re-exports the name from another crate. In a module that holds
  neither the owner, the type nor a constructor, only the re-exports and the
  `impl`s count;
- every constant, static and `pub use` whose name the test spells, with the items
  around it, outside a `#[cfg(test)]` module. A private import counts too when it
  sits in a module around the owner;
- the file's own attributes.

A tuple struct's constructor may be in another file. When the diff changes that
file at all, a test that calls the constructor has no known old answer, since
another file may have supplied it. The same holds when the diff removes a line
that declares a function of that name, removes or rewrites a `mod name;` line or a
`#[path]`, or adds a `#[path]`, a `cfg` other than `#[cfg(test)]`, or a `/*`.

A trait's method that takes `self` goes before an inherent one that takes
`&self`. So no row is read either when any file has an `impl` for the type of a trait
that may have a method called like the owner, as above, and the test's file may
have that trait in scope: it imports the name, or has a glob import from another
crate or from the workspace where a `use` hands it on. `Iterator` is always in
scope, and may answer for an owner called like one of its methods that take
`self` and give a `bool`, such as `is_sorted`. An `impl` of such a trait
that the diff removes, in any file it changes, counts the same way. A removed
line in another file that declares a method taking `self` with the owner's name,
and a removed derive that is not a standard or `serde` one, leave the old answer
unknown. A derive that stays does not count, and neither does the text of a file
the diff deletes: both are known limits.

When the two sides differ, the old answer is unknown. Comments, blank lines, a trailing comma,
visibility, `const fn`, the order of the items, attributes such as a standard `derive` and
`doc`, and every other item the diff adds, changes or removes do not count. That
includes what the test's expected value depends on without spelling its name (a
function the test calls, a constant behind another constant, a private import or a type or test-file alias,
a constant a macro or a trait `impl` supplies): when the diff changes one, the reading is the one any
owner gets (#20854).

Imports of the struct's name in other files do not decline the named-field
read: the struct sits beside the owner, and the owner-pin receiver reader has
established that the test's receiver has that type.

## Required Evidence

- The complete retained `authored-tokens` subject's six Rust sources,
  `tokens-fits-binding-predicate` row and public
  `literal_length_boundary` integration target cover the byte-length leaf,
  UTF-8/escape decoding, boundary distance, crossed rows, same-line and
  assertion-message calls, unsupported expressions/bodies, foreign owners,
  weak oracles and primitive-name shadowing.
- The #3215 reproduction flip (`observed end values: unknown` →
  `infection yes: Detected related test input at the changed boundary`,
  `end == start` observed) and the removal experiment: without the
  evaluator call the computed-local test regresses to `unknown`.
- Table-driven family tests in `value_transfer.rs` (each family with
  positive, negative, empty, multibyte, overflow, and boundary shapes —
  different inputs produce different exact results, so no family can
  be replaced by a constant).
- The classifier wiring test
  (`activation_evidence_resolves_computed_local_boundary_operands`) and
  the end-to-end diff-analysis test.
- The public `method_hop_relations` integration target (#9603) pins
  receiver-only rejection, helper reach despite a receiver-name collision,
  genuine bare and module-qualified free calls through the body fallback,
  and the existing relation fallback without a method hop.
- The public `method_hop_field_read_activation` integration target (#9603
  item 3) pins infection `yes` for `method-hop-field-read-hit` and refuses
  infection `yes` for `method-hop-field-read-trap` on the authored-method-hop
  subject, independent of the verdict-corpus exposure labels.
- Golden blast radius measured: the equality-boundary fixture flips
  (the intended behavior change) and `observation_unverified_call_deletion`
  gains the additive boolean observed-value fact; `cargo xtask goldens
  check` and `cargo xtask dogfood` green otherwise.

## Required guards

- The evaluator never runs arbitrary code; only the enumerated
  families with explicitly implemented semantics.
- Scope verification is mandatory: the initializer must feed the
  predicate through the #3294 live-span relation.
- Observation/discrimination still requires the test's own oracle; an
  exact input value establishes activation/infection evidence only.
- For a free owner reached through a method hop, related-test name matching
  uses the existing free-call reader for both captured calls and the full
  body fallback. A receiver-only spelling cannot supply owner-call identity
  or hide an actual helper relation; genuine bare and module-qualified free
  calls remain direct owner calls (#9603).
- Chain depth and literal size are bounded and the limit is disclosed
  (`Unsupported`), never silently truncated.
- Exact operand comparison uses the classifier's existing literal
  normalization (`comparable_value`): underscores are ignored and
  string quotes stripped, so a computed `"a_b"` compares equal to a
  literal `"ab"`. The normalization is pre-existing and applies
  identically to parameter operands.
- A flat owner prelude (#12771) may rebind what a boundary local reads.
  Every statement between the owner's opening brace and the local's `let`
  must be either `let NAME = !NAME;` for a parameter or
  `const NAME: <integer type> = <decimal literal>;`. There must be no
  braces, calls, macros or other statements, and no macro anywhere in the
  body. Each rebound name may be mentioned elsewhere in the owner only in
  the local's own initializer. A negated flag may appear there only as the
  `if` condition, which is then read flipped. A constant replaces the
  file's constant of that name. Any other shape keeps the earlier
  rebinding refusal (`local-boundary-flag-loop`'s `for si in [false]`
  stays unresolved).

- A local that folds to a plain integer is compared only against an
  integer cell of the other operand's parameter. A string cell is the
  literal inside a call argument (`to_string(parse("128.000 GiB"), true)`),
  not the compared number, so that row leaves the local unresolved and
  the boundary reads `infection_unknown` instead of a missing
  discriminator (#9276).
- An equality fact whose one side is an owner parameter and whose other
  side is a local that evaluated to a plain integer names the value, not
  the local (`bytes == 1024`, not `bytes == unit`), on either side of the
  comparison. A test helper that forwards its parameters
  (`fn expect_tier(want, bytes, si) { assert_eq!(want, tier(bytes, si)) }`)
  then pairs the call with its exact assertion through the same-test
  pairing, which matches `parameter == literal` terms against the
  literals the call feeds. A helper that computes an argument
  (`tier(bytes + 1, si)`) or asserts only that the result is non-empty
  still does not pair (#9509).

## Acceptance Examples

1. Accept: `end = input.rfind(delim).map_or(1, |idx| idx)` with
   `input = "ab"`, `delim = 'x'` → `end = 1` exactly; `start =
   delim.len_utf8()` → `1`; the boundary is observed.
2. Accept: `strip_prefix` absent → the `None` arm flows into the
   evaluated default.
3. Reject: exactness from a method outside the families
   (`input.to_ascii_uppercase().rfind(delim)`).
4. Reject: exactness through a non-identity closure
   (`map_or(1, |idx| idx + 0)`).
5. Reject: exactness from a dynamic input, a `map_or` default that is a
   local computed from the input rather than a literal or a bound input.
   When some rows evaluate and one row's chain is refused, the local stays
   unresolved: the refused row may sit on the boundary, so the other rows
   cannot support a missing discriminator.
6. Reject: exactness through a shadowed or out-of-scope binding (`let end =
   end + start - start;` between the chain and the comparison).
7. Accept: `let unit = if si { KIB } else { KB };` with `KIB = 1_024` and a
   related test calling the owner with `(1_024, true)`: `unit` is `1024`
   under that row, equals `bytes`, and the boundary is observed
   (`local-boundary-flag-hit`, `local-boundary-flag-negated`).
8. Reject: the same local with tests at `(1_000, true)` and `(1_024,
   false)`: each input is the other flag's boundary, no row sits on
   `unit`, and the verdict stays a gap (`local-boundary-flag-trap`).
9. Accept: `let si = !si;` before the same local, with tests at
   `(1_024, true)`, `(1_023, true)` and `(999, true)`: the flag the local
   reads is the opposite of the caller's literal, so `unit` is `1000` under
   every row, the pinned 1_024 is not the boundary, no row sits on `unit`,
   and the verdict is a gap (`local-boundary-flag-shadowed`, #12771). The
   rebinding is read only in a flat owner prelude (see Required guards);
   any other rebinding shape keeps the verdict unresolved.
10. Reject: `for si in [false] { let unit = if si { KIB } else { KB }; .. }`
    with tests at `(1_024, true)` (`local-boundary-flag-loop`).
11. Accept: a function-local `const KB: u64 = 2_000;` shadowing the file's
    `KB`, read by `let unit = KB;`: `unit` is `2000`, the rows at `1_000`
    and `2_500` are off it, and the verdict is a gap
    (`local-boundary-flag-alias`, #12771). Only a plain decimal integer
    `const` item in a flat owner prelude replaces the file constant; any
    other declaration keeps the verdict unresolved.
12. Reject: the real `bytesize` edit `bytes < unit` to `bytes <= unit`,
    whose only direct row binds `bytes` to a string literal: the verdict
    stays `infection_unknown` (`bytesize-format-unit-first-run`).
13. Accept: `fn check(expected: &str, size: Size, si: bool)` asserting on
    `size.hit_as(si)`, `hit_as(&self, si)` calling `hit(self.0, si)`, and a
    test calling `check("1 big", Size::kib(1), true)` with `pub const fn
    kib(count: u64) -> Self { Size(count * KIB) }`: the owner row is `bytes
    = 1024`, `si = true`, so infection reads `yes` at the changed boundary.
    The helper's one assertion compares the method's result, which returns
    the owner's result unchanged, so the exact pin pairs with the boundary
    row and the verdict is `exposed` (`method-hop-field-read-hit`, and
    `method-hop-field-read-name-collision` where the owner is named
    `to_string` and the helper also calls `expected.to_string()`).
14. Reject: the same chain with rows that never equal the selected unit
    (`method-hop-field-read-trap`): no boundary input is credited.
15. Reject: a receiver rebound before the call
    (`method-hop-field-read-rebound`): the earlier stop is kept.
16. Reject: a constructor argument that is neither a plain decimal literal nor
    a name bound by exactly one immutable `let NAME = <plain decimal>;` in the
    calling test body: an expression, a name with no `let`, a `mut` binding
    (reassigned or not), a second `let` of the name (literal or computed), a
    non-literal, suffixed, negative or text initializer, a tuple, `for`,
    `if let` or closure binding of the name, a binding copied from another
    name, a parameter of the test and a module constant each withdraw every
    row (`receiver_value` and `method_hop_rows` unit tests).
17. Reject: a constructor shape the product reader declines
    (`method-hop-field-read-second-ctor`, `Size::shifted(1)` shifts instead
    of multiplying): no receiver value is built.
18. Reject: a receiver that is not a parameter, a parameter typed as another
    type, two call sites, a non-unique method, a constructor whose body is
    not one tail expression, a product that overflows the field type, a
    shadowed, duplicated or imported constant, a tuple struct declared
    twice, a named-field struct, and `self.1` for a one-field struct: each
    keeps the earlier stop or withdraws the rows. These keep
    `infection_unknown`.
19. Accept: the same shape with a second caller of the owner that no test
    reaches (`method-hop-multi-caller-hit`, a `Display::fmt`).
20. Reject: one helper call reaching two callers of the owner, which carries
    reach and no value
    (`method-hop-multi-caller-both-reached`, `infection_unknown`); a method
    that transforms the result (`method-hop-transformed-result`) and a
    helper that drops it (`method-hop-unobserved-result`), both
    `propagation_unknown`.
21. Accept: `let base = 9;` with `score(base + 1)` and `score(base)` against
    `10 <= qty` reached through `order_discount`: the first argument folds to
    `10`, the second reads `9`, and the boundary is observed
    (`grid-bindings-computed-arg`).
22. Reject: a binding that may hold another value at the call: `mut`, a second
    `let`, a `for` pattern, a closure parameter, an `if let` and an assignment
    each keep the argument unread (`spec0158-fold-mutable-binding`,
    `spec0158-fold-shadowed-binding`).
23. Reject: an operand that is not a plain decimal binding or literal: a call,
    a method, a cast, a suffixed literal, a text or fractional or computed
    initializer, an unbound name, or arithmetic that underflows keeps the
    argument unread (`spec0158-fold-call-operand`).

24. Accept: an argument that computes over a same-file `const` or a
    nullary literal helper: `BASE + 1` and `BASE` against `10 <= qty`, and
    `big()` and `small()` against the same boundary, the helpers returning `10`
    and `9` (`spec0158-modfold-const-operand`,
    `spec0158-modfold-helper-call`, `old-surcharge-call-expression-input`).
25. Reject: a helper or constant the file does not pin down to one literal: a
    helper whose body computes, takes a parameter, or is declared a second
    time by a test-module copy that returns another value, a `const`
    declared again in the test body, and a helper declared only in a sibling
    module while the test glob-imports the name from elsewhere, keep the
    argument unread (`spec0158-modfold-helper-shadowed`,
    `spec0158-modfold-helper-computes`, `spec0158-modfold-const-shadowed`,
    `spec0158-modfold-helper-glob-import`).
26. Reject: a call shape that is not the bare helper: a path, a method call, a
    call with arguments or a cast around it keeps the argument unread
    (`argument_fold` unit tests).
27. Accept: a constructor argument that is a let-bound literal: `let count =
    1; check("1 big", Size::kib(count), true)` builds the receiver `Size(1024)`
    exactly as `Size::kib(1)` does, so the owner row is `bytes = 1024` and
    infection reads `yes` (`method-hop-field-read-nonliteral`). The name is
    read by the shared single-immutable-`let` authority
    (`value_resolution::test_let_bound_literal`), never a second scanner; the
    sibling rows `method-hop-field-read-rebound` (the helper rebinds the
    receiver) and `method-hop-field-read-second-ctor` (a constructor the reader
    declines) and `method-hop-multi-caller-both-reached` (two owner callers
    reached) stay `infection_unknown`.
28. Accept: `classify_tier(tier_from("9"))` and `classify_tier(tier_from("10"))`
    with the file's one `fn tier_from(text: &str) -> u32 { text.parse().unwrap() }`
    fold to the rows `tier = 9` and `tier = 10`, so the boundary `tier < 10`
    edited to `tier <= 10` is hit and the exact assertions credit it
    (`parse-fold-pinned`).
29. Accept without credit: inputs `grade_from("3")` and `grade_from("20")` fold,
    both sides are seen and no row sits on the boundary, so the edit reads
    `weakly_exposed` (`parse-fold-loose`).
30. Reject: the helper name is declared twice in the test file (a top-level
    identity `band_from` and, in the test's own `mod shifted` with `use
    super::*`, a shadowing `band_from` that adds 5). Picking either one is a
    guess, and the outer one places the inputs on the boundary the test never
    reaches, so the argument stays unread and the row stays `infection_unknown`
    (`parse-fold-ambiguous`); the other refusals (`Result` or struct result,
    `trim`, `unwrap_or`, cast, attribute, `async`, import, signed or padded
    literal, value out of range) are `parse_helper` unit tests.

## Test Mapping

Compound predicate boundary: `crates/ripr/src/analysis/classify/activation/tests.rs`
`a_compound_predicate_reads_only_its_one_changed_comparison` and
`crates/ripr/tests/compound_predicate_boundary.rs`.

`crates/ripr/src/analysis/classify/argument_fold/tests.rs` (every fold and refusal above);
`crates/ripr/src/analysis/classify/argument_fold/parse_helper/tests.rs` and `rust-verdict-corpus`
cases `parse-fold-pinned`, `parse-fold-loose` and `parse-fold-ambiguous` (the
string-parse fold);
`rust-verdict-corpus` cases `spec0158-modfold-const-operand`,
`spec0158-modfold-helper-call`, `spec0158-modfold-helper-shadowed`,
`spec0158-modfold-helper-computes`, `spec0158-modfold-const-shadowed` and
`spec0158-modfold-helper-glob-import`;
`crates/ripr/src/analysis/classify/value_transfer/tests.rs` `tests` (including
`literal_only_integer_expressions_fold_to_their_value` and
`literal_folding_refuses_everything_that_is_not_plain_integer_arithmetic`);
`crates/ripr/tests/literal_arithmetic_observation.rs`;
`crates/ripr/src/analysis/classify/activation/tests.rs`
`activation_evidence_resolves_computed_local_boundary_operands`,
`exact_values_compare_plain_decimals_by_digits_only` and
`an_integer_local_meets_only_an_integer_counterpart_cell`;
`crates/ripr/tests/local_value_transfer_semantics.rs` and fixture
`binding_value_semantics_fail_closed` (declared integer widths and eager
`map_or` defaults, with intrinsic-index, scoped-generic and safe-default controls);
`rust-verdict-corpus` cases `local-boundary-flag-hit`,
`local-boundary-flag-trap`, `local-boundary-flag-negated`,
`local-boundary-flag-shadowed`, `local-boundary-flag-loop` and
`local-boundary-flag-alias`;
`analysis/classify/helper_transfer/method_hop_tests.rs`,
`analysis/classify/helper_transfer/asserting_entry_tests.rs` (including the
wrong-owner import and rebinding negatives),
`analysis/classify/helper_transfer/multi_caller_tests.rs` (the multi-caller
rule: a chain whose callee has several direct callers binds through the one
caller a test reaches, and declines when no caller is reached, when two are
reached, when a test calls the callee directly, or when there are more than
eight callers),
`analysis/classify/helper_transfer/receiver_value/tests.rs` and
`analysis/classify/activation/method_hop_rows.rs` (every admit and decline
rule of the method hop and the receiver value),
`analysis/classify/activation/receiver_boundary.rs` (#17810 receiver-field boundary admit and decline rules);
`rust-verdict-corpus` cases `method-hop-field-read-hit`,
`method-hop-field-read-name-collision`, `method-hop-field-read-trap`, `method-hop-field-read-rebound`,
`method-hop-field-read-nonliteral` (credited since the let-bound literal) and `method-hop-field-read-second-ctor`;
`analysis/language/rust/mod.rs` end-to-end retarget+evaluation tests;
fixtures `binding_predicate_equality_boundary` (re-blessed flip) and
the #3295 family fixtures.

## Non-Goals

- No macro expansion, no arbitrary closure interpretation, no trait
  dispatch, no cross-function propagation (later #3215 slices).
- Literal-driven match arms are not an operand-value family: a match
  scrutinee reaches the retarget as a probe, but its arms feed sinks,
  not comparison operands; they stay unsupported until a sink-path
  slice consumes them.
- No propagation claim: operand exactness does not prove the changed
  value reaches an observable sink (`propagation_unknown` stays
  honest).

## Implementation Mapping

- `crates/ripr/src/analysis/classify/value_transfer.rs` — the typed evaluator.
- `crates/ripr/src/analysis/classify/argument_fold.rs` — the test-side argument fold and its
  `FoldScope` (the test's own file, for `const` operands and nullary
  helpers); the row reader (`owner_row_argument_values`) and same-test
  pairing consume it.
- `crates/ripr/src/analysis/classify/argument_fold/parse_helper.rs` — the string-parse fold of
  one whole `helper("DIGITS")` argument; the row reader reads it before the
  call-result reading, so a folded call is a row and an unfolded one stays a call.
- `crates/ripr/src/analysis/classify/activation.rs` — exact operand resolution and the
  boundary/missing-discriminator wiring; char-literal extraction in
  `scalar_values`; the method hop's receiver cell and `self.<index>`
  binding in `helper_transferred_rows` / `bind_helper_argument`.
- `crates/ripr/src/analysis/classify/helper_transfer.rs` — the method-hop resolution
  (`method_hop`), the free-callee caller filter (`chain_callers`, which drops a
  caller that only makes `x.name()` receiver calls, since a method call cannot
  resolve to a free fn) and the multi-caller rule (`resolve_multi_caller`).
- `crates/ripr/src/analysis/classifier/evidence/reach_only_chain.rs` — the gap a
  newly read chain keeps.
- `crates/ripr/src/analysis/classify/helper_transfer/receiver_value.rs` — the one reader of
  a receiver argument and of a `self.<index>` projection.

## Metrics

No new metric; computed-local boundary shapes move from
`infection_unknown`-adjacent weakness to observed-boundary evidence in
existing activation counts.
