# RIPR-SPEC-0159: Bounded helper-call transfer

Status: proposed

Issue: #3296 (parent #3215; builds on #3294 / RIPR-SPEC-0157 and
#3295 / RIPR-SPEC-0158). Classification of a uniqueness-only refusal:
#7080. Raw-identifier receiver/path not an entry: #7270. Reach and
stop presentation of that rewrite: #7272. Qualified
sibling of the uniqueness-stop hop is not an entry: #7268.
Helper-borne method entry and shared method names: #19010.

## Problem

After #3295, a changed binding inside a helper that related tests
reach only through a short call chain (`test -> classify ->
is_word_start`) still reports `no_static_path`: the relation stage
requires a direct call to the owner, the exact input literals never
cross the helper edge, and the transitive-reach walk (RIPR-SPEC-0114)
can only hint that a caller "may lead here" without changing anything.

## Behavior

- Identity-only prerequisite under #3215: the same helper-transfer producer
  may retain a selected root test declaration, qualified call expression,
  inherent callee SymbolId, root receiver struct declaration and direct helper
  call expression as source-bound spans. This separate receipt does not alter
  singleton-chain resolution, relatedness or exact-input rows. It requires a
  unique same-file plain inherent receiver, one top-level let initializer call
  at each selected edge (optionally followed by `?` without payload credit),
  complete parser-backed inventory and synchronous
  nongeneric declarations. Imports (including glob imports), aliases,
  competing names, traits, deferred code, macro calls/declarations, transforming or
  cfg attributes and multiple selected paths/occurrences refuse. A competing
  path on another root struct is noncompeting only when its member binds to one
  plain inherent function declaration. Associated constants, trait items and
  unresolved or ambiguous member declarations refuse; nominal type identity
  alone does not establish callable identity. Selected test/caller bodies form
  a closed direct-call scope: every nonselected direct call and qualified value
  reference must bind to a plain root function or inherent function declaration,
  regardless of its name. Unknown constants, trait members, external paths,
  computed callees and instance-method calls refuse. This deliberately narrows
  acceptance; checks may live in declared root functions, but their invocation,
  value flow and oracle ownership are not established here. Receipts may
  accompany a Partial returned-ledger witness; they add no propagation edge,
  activation, collection element/index, Config/Result payload or oracle credit.
  Wrapper-local collection/field propagation remains refused.

- One helper-transfer authority (`analysis/classify/helper_transfer.rs`)
  resolves the chain above the owner once; the relation stage
  (`find_related_tests`), the activation rows, and the call-operand
  evaluation all consume the same resolution.
- V1 transfers only: direct same-workspace calls with a **unique
  callee identity** (the #2971 workspace-complete uniqueness rule),
  **positional argument-to-parameter binding** where every bound
  argument is a literal or the caller's own parameter (resolved
  through that caller's rows), at most **3 hops**, **acyclic**, with a
  single caller and a single call site per hop.
- Multi-site reach (#14918): a caller that calls the helper at more than one
  direct site (separate lines, or two calls on one line such as
  `Ok((number(a)?, number(b)?))`) still resolves the hop, marked
  `multi_site`. Reach transfers, since a test that runs the caller runs the
  helper, but the hop is reach-only like a local-macro argument hop: no
  site's arguments stand for the others, so it binds no input rows, forwards
  no result, and admits no wrapper or entry pin. The finding's class then
  comes from the ordinary stages (a computed-argument chain reads
  `infection_unknown`), never from a single site's values. Only the hop
  directly above the owner, with a production caller, may be multi-site: a
  multi-site caller higher up keeps the chain stopped below it, so the
  single-site wrapper hops there still bind, and a test caller keeps relating
  directly.
- Several reached callers (#21668): when tests enter the owner through more
  than one production function, the first in source order stands with its hop
  marked `multi_site`, so it carries reach and binds no value. Tests through
  the other callers stay unrelated. This too holds only directly above the
  owner, and not where a test or test helper calls the owner itself.
- A call that names its types (`add::<u8>(x)`) is read as the plain call
  (#21668). Type arguments with a block, an arrow or a line break keep the
  "not statically splittable" stop.
- On resolution, a test that calls any resolved hop's caller relates
  to the helper-owned probe (`RelationReason::HelperOwnerCall`): the
  reach, observation, and oracle stages see the same related tests a
  direct call would produce. The owner's exact input rows bind down
  the chain, so #3295's boundary machinery evaluates the helper's
  operands with the tests' literals.
- Method hops (#5352): a hop may also bind at a method call site when
  identity is established by the impl, never by the bare name. A
  `self.<callee>(..)` site binds only when the caller and the callee
  are methods of the same impl self type; a call on a value
  constructed from the callee's type (`Parser { .. }.parse()`,
  `Parser::new(..).parse()`) binds only when the constructed type is
  the callee's impl type. A variable receiver (`parser.parse()`),
  another type's same-named method, and any other receiver fail
  closed. The callee name must still be unique in the workspace, and a
  constructed receiver whose type name the caller's file imports does
  not bind (the import may name another module's or crate's type).
  Forwarding accepts a caller tail that is exactly the identity-bound
  hop call, optionally wrapped in one constructor
  (`Some(Parser { .. }.parse())`), with nothing before the receiver
  (`0 * self.parse()` forwards nothing); the tail's receiver must itself
  bind to the same impl type as the recorded hop site, so a tail call
  on a different owner (`Other { .. }.parse()`) forwards nothing; a
  caller body containing `?` or an
  early `return` still refuses forwarding. An exact assertion on the
  entry's result pins a `return_value` owner through the chain under
  the same conditions as forwarding to the observed hops, with
  exactly one entry call in the assertion, that call being a whole
  operand of the equality (a projection such as `entry(1) % 2`, a
  path-qualified `other::entry(1)`, or an expectation computed through
  the entry, directly or through a test binding, is not credited). A
  `match_arm` owner whose
  scrutinee selection through the entry is not established (for
  example a `self.<field>` set through a `from_str` match behind `?`)
  keeps its fail-closed class; only its reach is established.
- Method entry (#9638): a test may enter the chain through a receiver call
  of a hop caller that is a method, `pool.grow(4)` for `fn grow(&mut self, ..)
  { self.try_grow(..) }`, the form the free-call entry test cannot see. The
  test relates as `HelperOwnerCall` only when the entry is an inherent
  (not trait-impl) method whose first parameter is `self`, `&self` or
  `&mut self`, in production source (no test or evidence role, no
  `#[cfg(test)]` item or impl), no hop between the owner and the entry goes
  through a macro argument, the test's only mentions of the name are
  receiver calls (a path call `Pool::grow(&mut pool, 4)` or a function value
  never counts), no test-local binding, nested `fn` or foreign import
  shadows the name, and every receiver is established as a value of the entry's own
  impl type: a `let` the test binds only to that type's constructor
  (`Pool::default()`, a `Self`-returning associated fn) or struct literal,
  or an inline constructor, read by the owner-pin receiver reader, with no
  foreign or aliased import of the type and exactly one workspace type
  (struct, enum, union or alias, in any module or file) of that name, so a
  same-named sibling-module type never stands for the forwarder's own. A receiver of std or external type
  (`vec.len()`, `HashSet::insert`, `String::is_empty`, an iterator's `next`),
  a parameter or a rebound name is not established and never relates the test.
  The entry being the one workspace function of its name (or, for a name
  other types' inherent methods share, the one inherent method of its name
  for its impl type, see "Helper-borne method entry and shared method names"
  below) and the identity of
  each hop come from chain construction, and the in-package condition from
  `find_related_tests`, not from this rule: a test in another package is
  refused end to end, though no single guard of that is mutation-pinned. It relates the test only:
  reach, infection and propagation still follow the rules above, so an
  entry that drops or transforms the owner's result keeps
  `propagation_unknown`, and an owner name with two candidates never forms
  the chain (`helper_transfer::test_calls_method_entry`). A forwarder that
  unwraps the owner's result with `unwrap_or_else` or `?` is a transform and
  still abstains, except an `unwrap_or_else` whose handler is a diverging
  workspace function (the diverging unwrap tail below); `mut self` (by value)
  is not admitted.
- Free-call entry pin (#9638): a return-value owner reached through free
  direct calls is pinned by an exact assertion on the entry, as a method hop
  is, when every observed hop is a plain bare-name call the workspace
  resolves to exactly one item: the callee is the one workspace function of
  its name, declared in the caller's own file and enclosing block scopes; it
  is not imported (a `use` of the name, a glob import or a
  `macro_rules!` of it refuses), rebound by the caller through any pattern,
  `let`, `const`, `static`, block-level `use` or nested `fn`, or a parameter
  (plain or pattern) of the caller; and no hop is a method call, a macro
  argument or a path-qualified call (`a::inner(x)`, `crate::inner(x)`). The
  entry is called by the test as a bare name, or (#9638) through the
  package's own library path with no `use` (`pkg::entry(..)`,
  `pkg::module::entry(..)`) when the relation's own-crate authority
  (`related_tests::own_crate_qualified_entry_path`) establishes that spelling: the
  test is a `tests/` crate root of the root package, the entry is an item of
  its library at that module path, and nothing in the test file or body can
  rebind the crate name (a local module, import, rename, glob import, item
  macro, `include!` or `let` of it refuses). The pin reads the established path as
  the entry's operand and adds no resolver of its own. The assertion keeps the
  same one-call,
  whole-operand, exact-value form the method pin requires. A hop
  tail forwards the call unchanged, or shifts it by a decimal integer
  literal (`inner(x) + 1`, `1 + inner(x)`, `inner(x) - 1`) when the owner and
  every observed hop caller declare a builtin integer return type that no
  workspace type or `use` item (an import or rename of the name, or a glob import other
  than a `super::*` / `self::*` glob in a scope that does not enclose the
  function, such as an inline `mod tests`) shadows: adding or subtracting a constant is injective on an
  integer type, so the exact value at the entry moves with the owner's.
  Multiplication, division, remainder, bit operations, negation, `1 - call`,
  a second operand that is not a literal, `as` casts, literal suffixes,
  method projections (`.min(..)`), a branch around the call, a swallowed
  result and a float, string or custom type (`impl Add<i64>`) keep the
  abstention (`propagation_unknown`). Cross-file and cross-crate owners,
  re-exports, aliases and module-qualified hop calls are not admitted: the
  bare name is only trusted where one scope declares it. Only the test's call
  of the entry may be crate-qualified.
- Line reach at the entry pin (#23587): the method and free-call entry pins
  also have to show that the pinned call ran the owner's changed line. Shown
  means one of: (1) every call of the owner that returns runs the line; (2)
  every other exit is empty and the assertion holds only for a filled result;
  (3) the chain hands the owner's result back unchanged and the pinned integer
  or `bool` literal is a value no other exit returns; (4) the literal
  arguments the chain hands on unchanged decide every enclosing `if`,
  `match`, `&&` or `||` towards the line, and neither an earlier statement nor
  anything evaluated earlier in the same expression can leave the owner.
- Readings (1) and (2) do not apply where the syntax tree puts the line in an
  `if` or `else` branch, a `match` arm, a `while`, `for` or `loop`, a closure,
  a labeled or `async` block, a nested `fn`, a `let ... else` block, or the
  right side of `&&` or `||`. Reading (3) refuses an owner with a `?`, a
  closure, a nested `fn`, a labeled `break` or a macro not known to fall
  through.
- A macro is known to fall through only when its name is on the fixed list
  (`log::` and `tracing::` paths included) and its arguments hold no `return`,
  `break`, `continue`, `yield`, `.await`, `?` after a value, or invocation of
  another macro off the list. No reading applies where an attribute other than
  a lint level sits on or around the line; where the owner invokes a listed
  bare name that the workspace defines with `macro_rules!`, or that the
  owner's file imports from outside `std`, `core`, `log` and `tracing` or
  through one of those roots when it may be the workspace's own; where a glob
  import of the owner's file starts at a name the owner's module binds, unless
  a `use` of the owner's module or of the top of its body, carrying no
  attribute other than a lint level, binds that name (only the name is
  compared, so an import of a type or value of the same name, such as
  `use std::error;`, also hides the glob, and such a pin is still credited);
  where a listed name is written with any other path, or with `std::`,
  `core::`, `alloc::`, `log::` or `tracing::` while that first segment may be
  the workspace's own; or where a macro outside the standard list has space
  before its `!`. A crate name may be the workspace's own when it names a
  workspace member or a dependency that is not from a registry or git, when
  an indexed file renames an `extern crate` to it, or, without a leading
  `::`, when the owner's module or body binds it with `mod` or `use`, or has
  a glob import while an indexed file binds it. In edition 2015, or an edition not read, a binding in any indexed file
  counts, also with a leading `::`. A leading `r#` is not part of a name
  where this reading compares macro, crate, module or constant names. Not
  read: a macro brought in by `#[macro_use]` or by a glob import of another
  crate, through `crate`, `super` or a second glob, or defined outside the
  indexed files; and an item macro call whose expansion declares a crate
  name's module or imports a macro (`decl!();` giving `mod log;`,
  `shim::mk!();` giving `use .. as debug;`), so such a pin is still credited.
- In reading (4) a condition may name an immutable `let NAME = <integer>;` of
  the body whose name no other pattern or `const` generic parameter of the
  owner binds (an integer literal of any radix, with no suffix; without a
  written type, only where every comparison that names it is against a
  parameter of an integer type that holds the value or an integer literal that
  type holds, or, against no parameter, where an `i8` holds the value and
  those literals); a `const` statement
  of the body, the only `const` or `static` of that name there; or a `const`
  that is an item of the same module node as the owner `fn` and the only item
  of that module with the name, where the module has no glob import, no import
  of the name and no item macro call. A `const` may carry lint levels only.
  No `const` is read under a name that a pattern, a parameter or a `const`
  generic parameter of the owner binds (a nested `fn`'s generic parameters do
  not count), and none for a method.
  No name is read when the body holds a `use` item or a statement macro call
  off the list.
- The line running is not the line's value mattering: a changed argument or
  element that the result discards is still credited. A pin that none of the
  readings shows is not credited, including a real catch whose argument a hop
  transforms or whose line sits in a shape not read. Not read either: an exit
  through a call such as `std::process::exit` before the line, so such a pin
  is still credited.
- Computed chain-edge argument (#9638): a hop argument that is a closed integer
  expression over the hop caller's own parameters (`add_fee(items * 10)`)
  binds the owner's parameter when the test calls the entry with an exact
  decimal literal row. The shared evaluator (`evaluate_initializer`, as the
  RIPR-SPEC-0158 test-side fold) computes it from decimal literals, those
  parameter names, `+ - * / %` and parentheses only. The caller's parameter
  must be declared `i32`, `i64`, `i128`, `isize`, `u32`, `u64`, `u128` or
  `usize` and never be rebound in the caller (`let`, assignment, pattern);
  an overflow, an underflow, a division by zero or a result at the evaluator's
  bound leaves the argument unread. A call, method, field, cast, suffixed
  literal, constant, static, unary sign, macro hop, narrow, aliased or generic
  type, or an expression naming no parameter keeps the abstention
  (`infection_unknown`). The fold adds no reading of its own: a non-literal
  test input or an input on which the owners agree reads as it does for the
  same chain with the argument passed straight through.
- Diverging unwrap tail (#9638): a hop caller whose tail is exactly
  `<hop call>.unwrap_or_else(<handler>)` forwards the owner's result when
  `<handler>` is a path to a workspace function that only diverges, so the
  owner's `Ok` value passes through unchanged and the error path never
  returns. The handler is `name` (a free function) or `Type::name` (an
  inherent associated function of that type, or `Self::name`); it must be the
  one workspace function of its name, outside test or evidence source, with
  no local binding, `use .. as` rename or foreign import of the name (or of
  the type) in the caller's file, no other mention of the name in the caller
  (a parameter, nested `fn`/`const`/`static`/`let` or a glob import in its
  body), defined in the caller's own file, inline module and enclosing
  function scope (read by whole-word item parsing, so a function whose
  signature or name spells `impl` still opens its own scope), with a `Type::` qualifier that is the workspace type and
  not a generic parameter, local item or import of the same name, called on a
  hop whose callee declares `Result<..>` or `Option<..>` with no workspace
  type of that name and no `use` in the callee's file binding that name to a non-std item or glob-importing a non-`super`/`self` module, and its whole body must be one
  unconditional `panic!`, `unreachable!`, `unimplemented!`, `todo!` (none
  rebound by a user macro or import) or `std::process::abort()` /
  `std::process::exit(..)` (with no item, import or `use` binding named `std`
  other than the standard crate anywhere in the workspace). Everything else keeps the abstention: a
  closure (even one that panics), a substituting handler (`unwrap_or(..)`,
  `unwrap_or_default()`, `|_| false`), a handler that sometimes returns, a
  module-qualified, generic or external path, `.ok()`, `.is_ok()`,
  `.unwrap()`, `.expect(..)`, and any further operation on the unwrapped
  value. A handler declared `-> !` is not read: it does not type-check as a
  handler for a value-returning forwarder. The forwarder resolved this way
  must still return a value an exact assertion can pin. A unit-returning
  forwarder (`fn grow(&mut self, n) { self.try_grow(n).unwrap_or_else(..) }`)
  stays out of scope: its effect is observed through state
  (`!v.spilled()`), which needs a state-observation rule this slice does not
  add (`helper_transfer::diverging_handlers`).
- A function passed by its name (#22144): `v.iter().map(price)`,
  `v.sort_by(by_len)` and `r.map_err(Self::wrap)` call the function there, for
  a test and for a function between the test and the owner. The method must be
  one of the standard ones that run their last argument (of `Iterator`,
  `Option`, `Result`, slices, `Vec` and map entries; both arguments of
  `map_or_else`), and the argument a plain path on the line of the method's
  name. A name that the calling function binds itself, a type or variant
  (`map(Some)`) and any other method (`registry.register(price)`) add nothing.
  The call carries no argument, so it relates a test and lends no input.
- The chain relation outranks any file-path, test-name or token
  proximity reason (#6694, #6672): a test that calls a resolved hop's
  caller relates as `HelperOwnerCall`, not `same_test_file`,
  `owner_named_test` or `weak_token_substring`. A test that calls no hop
  caller keeps its proximity reason.
- A hop-caller call that a test-local binding shadows (a nested
  `fn <name>` anywhere in the test body, or a `let` binding naming it at
  or before the call, such as `let order_discount = |_: u32| 5;`) is not a
  call of the hop caller: it earns no `HelperOwnerCall` and binds no row
  down the chain. The shadow authority is the seam-call one: parser body
  facts on parser-backed files, the masked-body lexical scanners
  otherwise. The call is also treated as shadowed (fail closed) when the
  hop caller's name is not unique among workspace functions (a same-named
  `fn` in `mod tests` or a test file), or when the test's file imports
  another item under that name: a `use .. as <name>` rename, or a `use`
  of `<name>` from a foreign crate. Known gap (#3727): the parser path
  collects only `let` statements, so `if let`/`while let`, match-arm,
  closure-parameter, `for` and macro-introduced bindings do not shadow on
  parser-backed files. That uniqueness refusal stays fail-closed for
  relation and row transfer.   When no other relation remains *and* a test
  calls the ambiguous name as a free function or path-qualified
  associated function (or a non-unique caller of it, such as
  `from_str` wrapping a non-unique `parse`), the finding is
  `static_unknown` naming that function, not `no_static_path` (#7080).
  That rewrite sets reach to `unknown` with an identity summary (not
  `no`) and emits `helper_identity_unresolved` rather than
  `static_probe_unknown` (#7272). Human stop text uses the domain
  `describe()` gloss, which names callee-identity, not a missing probe
  shape (ADR 0019).
  A uniqueness stop that no test enters — including a unique wrapper of a
  non-unique helper (`outer` wrapping a second `inner`), or a receiver
  call that only shares the bare name (`req.parse()`, `req.r#parse()`)
  even when that line also contains the string or comment text `parse(` —
  stays `no_static_path`. A foreign-qualified raw identifier
  (`foreign::r#parse()`) is not a workspace free-function entry. Bare
  `r#parse(...)` is the same identifier as `parse(...)` and still enters
  (#7270). Spaced and turbofish calls the extractor records
  (`parse (...)`, `parse::<T>(...)`) still enter. A path-qualified call
  enters only when some workspace function of that name could be the `T`
  in `T::name(` (`VersionReq::from_str` yes; `serde_json::from_str` no).
  When the uniqueness-stop name is also a resolved hop (`A::parse`
  calling unique `op`), a type-qualified sibling (`B::parse`) does not
  enter that hop; bind the hop like extras already bind wrappers
  (`tests_call_function`). Bare unresolved `parse(...)` still enters
  (#7268 / #7080).
  When the uniqueness-stop name is the changed owner's own name, so no
  hop is resolved (a free `fn kb` beside `ByteSize::kb`), a call spelled
  through another same-named function's own self type does not enter the
  owner: `ByteSize::kb(..)` never targets the free function and
  `Other::kb(..)` never targets `ByteSize::kb`, so a suite that calls
  only the sibling leaves the owner `no_static_path`. Only that positive
  identification removes an entry. A qualifier that is no same-named
  impl's self type (a module path such as `units::kb(..)`, a type alias,
  a renamed import) is not resolved and enters exactly as the name-only
  rule above decides, a bare `kb(...)` still enters, and an owner whose
  impl context is unknown (a trait default method, a blanket impl)
  competes for every type path (#18921). Known limit: the qualifier is
  matched by name, so a module or renamed import spelled exactly like a
  sibling's self type (`mod Foo` beside `impl Foo`) is read as that type.
  A same-named definition in a plain integration-test target (a file under
  `tests/` of a package that compiles every file in place) is another
  entity, not a second candidate: that target is its own crate, so its
  helper `comparator` cannot be the private `fn comparator` of `src/`, and
  a production caller cannot name it. When exactly one definition remains
  outside such targets and it is private to its crate, chain resolution
  treats the name as unique (#18829), and that one definition is the
  chain's callee at every by-name lookup on the chain path (caller
  discovery, the member-package check, call-site binding): index order is
  file order, so a first match could be a member package's test helper
  (`crates/support/tests/api.rs` sorts before `src/lib.rs`), whose own
  tests must never be related to the production function. The admission
  holds for that definition only: a chain whose caller is the test target's
  same-named function does not climb above it by name, so the production
  function's callers are never placed above a hop they do not reach. A `pub`
  definition, two production definitions, or an unreadable placement keep
  the refusal. The refusal
  names its definitions as `path:line` (ordered by path then numeric line,
  forward slashes, at most five listed then `and N more`) and its next step
  asks for a full path call or a rename of one same-named function, not a
  disambiguation the user cannot perform. A test file mounted into the
  production crate by `#[path]` or `include!`, and a helper under `src/`,
  are not separate targets and keep the refusal. For the issue's shape, once
  the false name clash is removed the finding reads `no_static_path` with the
  named limit `rust_integration_public_api_path_unresolved` (a test may reach
  this change through a call path ripr does not trace), the same class the
  analyzer already gives this shape when no test helper shares the name; it
  is advisory and does not offer a repair start. The relation and row
  transfer rules above are unchanged; the finding lands on the class the
  remaining evidence supports.
  A wrapper-local or test-local `fn`/`let` of the refused name, including
  on a lexical-fallback file, is not an entry. An `fn` item on the call
  line (`fn parse() { ... }`) is not a free-function entry.
- Hop propagation (#6780): for probe families observed through the
  owner's returned value (every family except `side_effect` and
  `call_deletion`), when the related tests reach the owner only
  through the chain (some `HelperOwnerCall`, no `DirectOwnerCall`), the
  owner's result must be forwarded unchanged through every hop up to the
  highest hop whose caller a `HelperOwnerCall` test calls directly (the
  maximum across those tests); hops above it are not checked, because no
  related test observes their result. When any such test's directly
  called hop cannot be found, the whole chain is checked (fail closed).
  A hop forwards when its caller has no `return` or `?`, does not rebind
  or assign a parameter it forwards, and its tail is the hop call itself
  or `if <call> { L1 } else { L2 }` / `if !<call> ..` with literals `L1`,
  `L2` of distinct value. Otherwise the propagation stage is `unknown`
  (`helper_result_not_forwarded`), so the finding abstains instead of
  crediting the entry's oracle or reporting a gap. Arithmetic or
  let-bound use of the result is not followed in V1.
- Weak oracle behind a non-forwarding hop (#7549): the abstention above
  does not apply when every observed hop's caller is production code;
  every observed call hop carries its callee's value as data (allowlist:
  the callee declares a std string or scalar return type (`&str`,
  `&'static str`, `String`, `char`, an integer or a float), since a user
  type's `Display`, `Clone`, `From` or `Add` impl may decide on the value;
  the std name must also be unshadowed (#7666): a type alias or a
  `struct`/`enum`/`union` of that name anywhere in the workspace (a `trait`
  cannot be a return type and is not counted), a `type $n` / `struct $n`
  item generated by any `macro_rules!` body in the workspace, a generic
  parameter of the callee or its enclosing `impl` with that name, a `use`
  that binds it (including `use crate::m::Mode as String`), a glob from an
  external crate, or a `crate::`/`super::`/`self::` glob while the workspace
  defines, aliases or imports the name anywhere (the glob's target module is
  not resolved; the whole workspace is asked, fail closed), or a module,
  `use .. as std` or `extern crate x as std` redirecting `std`/`core`/
  `alloc`, makes the return type a user type, so the hop does not carry
  data; a `use` of the real std item (`use std::string::String;`, no rename
  to another name, std roots not rebound) and a glob from `std`/`core`/
  `alloc` bind nothing, and an explicit `std::string::String`, `::std::` or
  `alloc::` path names the std item itself and passes;
  the caller parses cleanly, does not return `bool`, and its body is one
  tail expression naming the callee, so no call is evaluated and
  discarded; it calls only its
  callee, `Some`/`Ok`/`Err`/`String::from`/`Box::new` and the
  argument-free methods `to_string`/`to_owned`/`clone`; its only
  operator is `+` with a string literal operand; its only macros are
  `format!` and `concat!`, whose tokens name only the callee, the caller's
  parameters and those methods; anything else, including a branch, loop,
  early exit, `?`, cast, closure, index, any other call such as
  `check(title())`, `port_str().parse()` or `TABLE.get(key())`, and any
  other operator, fails the check); no `HelperOwnerCall` test uses `?`,
  `unwrap` or `expect`; and those tests hold at least one assertion, each
  a relational, broad-error or smoke oracle written as a plain `assert!`
  whose condition, under any `!` or parentheses, is an ordering or `!=`
  comparison whose operands are each a non-`bool` literal, a plain call or
  a plain call's `.len()` (`assert!(banner().len() > 0)`), or an
  argument-free `is_empty`/`is_some`/`is_none`/`is_ok`/`is_err` directly on
  a plain call (`assert!(!banner().is_empty())`). A plain call is a path
  call whose arguments are non-`bool` literals, paths or references to
  them; a local binding, a cast or any other method in between
  (`banner().strip_prefix("ripr!").is_some()`) may hold an exact decision. The caller
  then hands the owner's value on as data and the oracle cannot
  discriminate that data exactly, so the existing evidence (the weak
  oracle's gap) stands without pairing. A caller that decides on the
  owner's value, itself or through anything it calls (`if title() ==
  "ripr" { Ok(()) } else { Err(()) }` or `check(title())` under
  `assert!(parse().is_ok())`), can turn a loose check into an exact pin, so
  it keeps the abstention, as do any exact, snapshot, mock or unknown
  oracle, a bare `assert!(caller(..))`, an `==` comparison, any other
  projection and a test-local hop caller (fail closed). Effect families
  take this only when every observed hop is a local-macro argument hop
  (RIPR-SPEC-0117 example 7), whose unexpanded body is not checked for
  data carrying; a plain fn hop above it keeps the target-passing rule.
- Exact oracle behind a data-carrying hop (#11248): for a return-value
  probe, an exact value at the entry pins the owner's value through
  a hop when the owner and every observed hop caller declare a std string
  or scalar return type that no workspace type or import shadows, and the
  caller is one tail expression the weak-oracle rule above accepts as
  carrying its callee as data. Only an injective carry counts: every
  string literal in the caller uses plain `{}` placeholders, so a width,
  precision, radix or `{:?}` spec (which can drop or re-render the value),
  a positional or named argument, a bitwise `&` on the value
  (`format!("{}", base() & 1)`), the callee nested in its own arguments, a
  parameter that shares a method's name and a user `Display`/`From` impl keep
  the abstention. The free-call chain identity rule and the owner-call entry
  pin still apply. A whole-body bare parenthesized `concat!(...)` with one or more readable
  string literals, totaling at most 512 decoded bytes, is evaluated only if the workspace cannot rebind the macro; its exact
  return receives a direct witness. Nested macros, nonliteral and non-string
  operands, empty, bracketed or braced calls, qualified calls and ambiguous
  bindings stay opaque.
  Corpus: `spec0117-external-std-macro`, `format-forward-to-string-credits`
  and `old-title-through-format-macro` credit;
  `format-forward-precision-hides-value` and
  `format-forward-bitand-hides-value` keep abstaining.
- Effect propagation (#6780): a `side_effect` or `call_deletion` probe
  acts on state rather than on a returned value, so it is not judged by
  result forwarding. Under the same chain-only reach and the same
  observed-hop bound, it keeps its owner-local effect-sink propagation
  only when the probe expression names at least one owner parameter (the
  effect target, `out` in `out.push(10)`) and every observed hop passes
  each such parameter through as one of its own parameters, by name and
  not rebound or assigned (`wrapper(out) { record(out) }`). Any other
  argument at that position — a fresh temporary (`record(&mut
  Vec::new())`), a wrapper-local (`let mut v = ..; record(&mut v)`), a
  field, a static or an expression — and a probe that names no owner
  parameter make propagation `unknown` (`helper_result_not_forwarded`):
  the caller's test cannot see that state, so the finding abstains.
- Returned mutable-ledger identity (#3215, ub-review #1363): a constructed
  field directly inside a record passed to an owner parameter's `push` can
  retain the first helper hop's mutable argument and returned local binding in
  `PropagationWitnessV1`. The source field must match uniquely by owner, line
  and normalized field expression: probe locations do not retain occurrence
  offsets, so identical same-line fields refuse identity. The call must be the
  caller's final statement, and its
  exact `&mut local` argument must match the resolved hop. Mutability comes
  from parsed `RefType`/`RefExpr` tokens, never a canonicalized text prefix;
  shared `&mutLedger` types and `&mut_errors` arguments refuse, as do raw
  pointers. The local must have
  one mutable binding and no assignment, and the tail must return that local.
  Caller and owner must share source/type scope and the declared return type
  must match the parameter's pointee, without generic substitutions. Both
  declarations must bind uniquely to the indexed source, be synchronous and
  unattributed direct items in the same lexical source-file/module scope, with
  unique direct declaration names. Const/static/block-local declarations,
  associated functions, attributed enclosing modules (which may rewrite their
  declarations), conditional declarations and different module scopes
  refuse. Attribute checks reuse `attrs_including_inner`, covering function
  bodies and module item lists as well as outer attributes. Source-file inner
  attributes also refuse, except inert lint/doc attributes; no cfg evaluator or
  expansion is introduced. SymbolId prefixes or a free-function fact alone are insufficient.
  Fact body fragments alone omit qualifiers and cannot establish execution. Caller
  imports, callee-named signature/body bindings (including raw names and
  destructuring patterns), value/item declarations, and opaque item/statement macro
  expansions refuse the unqualified helper edge. The owner parameter must be
  its sole matching binding. The same parser-owned opaque-binding boundary
  refuses imports (direct, glob, alias and grouped) and item/statement macro
  expansions in both owner and caller bodies. The returned local also requires
  a sole matching full-function binding. Scoped expression tails introduce no
  binding visible to a subsequent call/push and remain admissible. Rebound,
  shadowed, discarded, sibling-field, transformed-return and later-write cases
  refuse this transfer. This is **partial identity evidence**, not an exception
  to the complete propagation refusal above. A pushed element remains a
  candidate, and the first observer boundary is named
  `returned_mutable_ledger_observer_unresolved`; Config field assignment, index
  selection, preceding appends, branch activation, and exact field observation
  remain unestablished. No oracle, score or exposure class is strengthened.
  This observer limitation replaces the ordinary forwarding refusal only when
  tests directly observe the proved first-hop caller. Higher observed wrappers
  retain `helper_result_not_forwarded`; their identity is not established here.
  The bounded identity endpoints use these authorities consistently:

  | Endpoint | Named-binding authority | Opaque-binding refusal | Other constraints |
  |---|---|---|---|
  | Owner push receiver | Exactly one ordinary/raw full-function binding, the parameter | Owner-body imports and statement/item expansions | Exact field/receiver and mutable parameter; no rebind; synchronous source owner |
  | Caller helper callee | No ordinary/raw full-function binding shadows the resolved owner | Caller-body imports and statement/item expansions | Same file/scope; final direct call matches resolved arguments |
  | Caller returned local | Exactly one ordinary/raw full-function binding, the mutable local | Same caller-body refusal | Direct local declaration, no assignment, exact mutable argument and tail return |

- Boundary pairing through the entry (RIPR-SPEC-0186) reads only rows
  recomputed from the asserting test, and requires the assertion's
  subject to hold exactly one entry call whose arguments are each a whole
  literal, identifier or path; a scalar buried in a compound argument
  (`entry(std::cmp::max(10, 50))`, `entry(10 * 2)`) does not pair.
- A hop argument that is a caller parameter the caller rebinds or assigns
  (`let qty = qty * 2;`, `qty += 1`, a `let`/`for`/closure/match pattern
  naming it) stops the row transfer like a computed argument.
- A comparison operand that is a **direct call to a unique helper**
  (`is_word_start(input, 0) == want`) evaluates through the helper's
  return when the body is simple single-line `let` statements plus a
  bare-binding tail expression evaluated through the #3295 families.
  Anything else fails closed.
- The test-to-entry edge is a direct free-function call. A test in the entry's
  own file may also spell it `super::entry(..)` or `crate::entry(..)` (the
  latter with the entry's inline modules, in a crate root file) when the
  same-file call resolver settles that path on the entry (#21087). One more
  qualified spelling also counts (#8999): an integration test under `tests/` of the
  root package calling a crate-root item of that package's `src/lib.rs`
  as `<lib>::entry(..)` with no `use`, where `<lib>` is the root manifest's
  `[lib] name`, else its package name with hyphens folded to underscores
  (the package name is not a second spelling when `[lib] name` differs; a
  moved `[lib] path` admits nothing). The entry may also sit in a
  `src/` file module or inline module composed under that library, spelled
  with its exact module path (`<lib>::inner::entry(..)`; a segment that is
  not the entry's module path, `crate::`/`self::`/bare `inner::` forms and
  a `use <lib>::inner;` module import are refused), only when no file of
  the package carries a `#[path]` attribute and no binary root also
  declares the module. A module-qualified entry is also refused when any
  `src/` file of the package declares a module segment other than exactly
  once, puts `cfg`/`cfg_attr` on that declaration, an enclosing inline
  module or the entry's own file (read from parsed module items, so a
  comment or string cannot hide the attribute), defines a macro, invokes a
  macro in item position, or does not parse; and for any qualified spelling
  when the test crate invokes an `include`-family macro however its tokens
  are spaced or commented. Imports of the entry (`use <lib>::inner::{entry, ..}`)
  with a bare call were already related; that bare-call route is now
  refused too when the test file imports a path starting with the library's
  name and the file aliases, imports, globs or declares that name, or
  invokes an `include`-family macro, defines a macro or invokes any macro in
  item position (an expansion may declare the name; the prefix then may not
  name the library), imports the entry's name through any `self::`/`crate::`/`super::` path
  (only `crate::` from a unit test under `src/` and the resolved relative
  imports below are credited), or when any
  `const`/`static` of that name appears anywhere in the test file.

  The imported suffix is resolved, not only the prefix: an import of the
  entry's name through the library must spell the entry's definition module
  path exactly (`<lib>::<module path>::<entry>`), or be the crate-root
  `<lib>::<entry>` of a plain unaliased top-level crate-root `pub use` of that same
  path (a `use` inside another module, a non-`pub` use, a glob or macro at
  the root, or any other root item named like the entry refuses). A path reaching the name through another module (a re-export such as
  `pub mod foreign { pub use std::cmp::max; }`), an aliased tail, or an entry
  whose definition path is unknown refuses.

  A lone root glob delivers a crate-root entry the same way (#15073). An
  integration test under `tests/` whose file holds exactly one glob import,
  spelled `<lib>::*` with no alias, as a top-level item of the file, and
  whose test is a top-level function of that file, reaches a bare-called entry that is
  defined in `src/lib.rs` or re-exported there by the single plain root
  `pub use` described above. The library must bind the entry's module path as
  below. A second glob anywhere in the test file or body (`use std::cmp::*;`
  could bring another binding of the name), a glob out of scope at the test
  (in a sibling module, a nested block or the test's own body), a test inside
  a module, a second `fn` of the test's name anywhere in the file (it
  could be the matched test), a glob of a library module
  (`use <lib>::m::*;`), a glob in a unit test under `src/`, an entry the root
  does not re-export, and every other refusal in this section keep the bare
  call unrelated. Any item the test file declares under the entry's name, at
  any depth (a `fn`, a tuple `struct`, a `const`, a module, a macro), beats the
  glob and keeps the call unrelated, as does a test file that does not parse
  cleanly.

  The library must also bind that module path to the entry's file: every
  file-module segment is declared once by an unconditional, un-remapped
  out-of-line `mod <segment>;` at the top level of the previous file, with no
  other module of that name beside it, and the chain from `src/lib.rs` must
  end at the indexed definition's file (a `#[path]` that compiles the file
  under another name, a same-named inline module, or an orphan declared only
  inside another module refuses). A `#[path]` on an unrelated declaration and a
  binary root that also declares the module do not refuse.

  Known limits (a proper path resolver is a follow-up to #8999): the bare-call
  route credits only a direct `use <lib>::..` import (list imports included)
  where nothing in the test file can shadow the library name. An integration
  test may also import through exactly one test-crate module that `pub use`s a
  library module (`use self::<module>::<path>::<entry>;` when the resolver
  proves the hop). Valid but still
  refused routes: an extern-crate alias,
  `super::public_api::..` re-export routes and unresolved `self::` routes through a
  decoy test-crate module; the const/static
  veto is file-wide, so a same-named value inside an unrelated module also
  refuses. The package-wide macro-definition and item-position-macro scan on
  the library side is deliberately coarse and fail-closed. A bare call is read from the masked file at
  its own line, so a spelling only in a string or comment is not a call.
  The qualified spelling is refused for:
  - a path longer or shorter than the entry's own, or another crate name;
  - a test file that declares any item, `let`, closure or typed parameter
    named like the crate, declares a module (`mod <lib>;` or inline) under
    the library's name, aliases anything to that name (`use x as <lib>`), or
    imports a path ending in it (raw `r#` spellings included);
  - a raw `r#` module segment, a glob import, an `include`-family macro
    however its tokens are spaced or commented, a macro definition, or any
    macro invoked in item position in the test file (an expansion may
    declare a module named like the library);
  - a unit test inside `src/`, a test module child (only `tests/<name>.rs`
    and `tests/<name>/main.rs` roots qualify), a workspace member's entry or
    a `src/main.rs` entry;
  - a call spelled only in a string or comment, including a multiline raw
    string or block comment that ends on a line holding a real call (the
    call is read from the masked file at its own line);
  - an entry whose module path is not placed under the library (a
    binary-shared module, a `#[path]` package, a module not declared
    exactly once, or declared under `cfg`/`cfg_attr`).

  A refused case may still render `limitation_last_established_edge: test -> entry`
  from the pre-existing name-only hint path (SPEC-0114/0115); that is a
  projection wording limit, not a reach promotion (tracked in #10026).

  Binders inside macro token trees are not seen by the shadow veto and still
  link (for example `assert_eq!({ let max = other as fn(u32, u32) -> u32; max(10, 5) }, 10)`,
  a closure parameter `|max| max(10, 5)` inside `assert!`, a `match` arm
  binding, or a block-local `fn` inside a macro argument); this is a named
  limit tracked in #9971.

  A relative `use super::<entry>;`, `use super::super::..`, `use super::<module>::<entry>;`
  or `use self::<module>::<entry>;` (#9971) in a unit test under the root
  package's `src/` is resolved against the test file's own module (read from
  the layout) to an absolute module path, and is credited only when that path
  equals the entry's definition module path and both sides are bound: the
  entry by the library declaration chain above, the test file by an
  unconditional, un-remapped chain from `src/lib.rs` whose only `cfg` is a bare
  `#[cfg(test)]` on the test module's own out-of-line declaration and which
  passes through no inline module. Inside the test file each `use` item that
  spells the import is resolved from its own position (#10279): the inline
  modules around it extend the file's module before `self`/`super` apply, so
  the default in-file layout `#[cfg(test)] mod tests { use super::<entry>; }`
  beside the entry resolves to the entry's module, while `super` from
  `flat::tests` names `flat`. Every such item in the file must resolve to the
  entry's module, and one must sit in the same inline module as the test
  function: an import in a sibling module does not bind the test's bare call. It refuses (verdict-corpus rows and the
  honesty corpus pin each): any `#[path]` in the package, a test file in a
  workspace member or under `tests/`, a spelling whose inline-module scope
  resolves elsewhere or past the crate root, a glob import,
  `cfg`-gated `use`, inner `cfg`, macro definition or item-position macro in the
  test file, a renamed or function-local import, a path through `self`/`super`/
  `crate` again or past the crate root, a path that resolves to another module
  or only re-exports the entry, a `cfg`/`cfg_attr`-gated, duplicated or
  `#[path]`-remapped declaration on the chain, and every nearer-binding veto
  above (a body `let`, closure parameter, `fn`, `const`, `static` or tuple
  struct of the entry's name). Verdict-corpus row
  `spec0236-seam-private-tier-src-test-chain` (`use super::checkout;` in
  `src/checkout_tests.rs`, declared `#[cfg(test)] mod checkout_tests;`) is the
  recovered positive; fixture `module_reach_super_import_in_file_tests` is the
  in-file positive and `module_reach_super_import_in_file_wrong_module` its
  wrong-scope counterexample. An in-file import that resolves to another module
  only re-exporting the entry (`mod flat { pub use crate::<entry>; mod tests {
  use super::<entry>; } }`) is an accepted conservative loss, as is a test function nested inside another
  function. Still refused, tracked in #9971: a test module on a
  declaration chain that passes through an inline module (the library index
  does not place such a file in a module context either), a test module under
  a `cfg(test)`-gated parent, and the other routes listed above.

  Accepted conservative losses (tracked in #9971): the fully qualified
  spelling of a crate-root re-export of an inline-module entry
  (`qual_reach::entry(..)` for `mod inner { pub fn entry }` plus
  `pub use inner::entry;`) is refused because the spelled path is shorter than
  the entry's module path (the bare `use qual_reach::entry;` import links); and
  module visibility is not checked, so a spelling through a private module
  (which would not compile) is credited like a public one; and
  the library-binding proof reparses every non-test source file once per module
  segment, a coarse cost boundary left unmemoized.

  Fail-open shapes kept as known limits (tracked in #9971): the bare-call
  prefix proof returns the older name-only result when the package has no
  resolvable `[lib]` name (a moved `[lib] path`), when the entry sits in a
  workspace member, and when the test file has no own-crate import at all
  (for example `mod foo { pub use std::cmp; } use self::foo::cmp::max;` in a
  member crate). A body-local value item of the entry's name (`fn`, `const`, `static`,
  tuple or unit `struct`) whose block holds the call refuses; type-namespace
  items (`type`, `trait`, `enum`, `union`, `mod`, braced `struct`) do not
  shadow a value call.

  The edge
  carries relation only: argument rows and entry pairing still read a
  direct call site, so the qualified spelling adds no new value-credit
  path of its own (the argument reader may still read a qualified
  literal on its own terms). (A path-form guard for absolute paths exists in code as defense in
  depth; no test exercises it.)
- Every unsupported edge is named, never silently dropped: non-unique
  callee, incomplete workspace index, recursion, multiple callers,
  multiple call sites, computed (non-literal, non-parameter)
  arguments, hop-bound exhaustion, and unsupported return bodies.

## One-hop primitive field observation

A field-construction value probe may carry its existing complete local witness
through one production free-function wrapper when that wrapper's sole tail is
`owner(parameters...).changed_field`. Both functions are unique, same-file,
unattributed root functions with immutable `usize` parameters. The owner solely
returns a local record literal whose fields are declared builtin `usize`, with
initializers restricted to decimal literals, parameters, parentheses and `+`/`-`
within a depth budget of 16. The workspace must satisfy the existing closed-field
premise and contain no impl blocks or procedural-macro declarations.

The observer must be an admitted, executing plain `#[test]` assertion in the
same file: `assert_eq!(wrapper(decimal_literals...), decimal_literal)` (either
operand order). The existing propagation witness carries the exact field,
owner, wrapper, source and assertion identities with semantic and validation
digests. Reach and an unrelated strong equality cannot be pooled into a path.
Wrong-sink, discarded-result and sibling-field assertions keep the existing
`helper_result_not_forwarded` refusal.

This exception does not support indexing, collections, method receivers, nested
helpers, let-bound or transformed projections, aliases, custom impls, generated
code, test-helper wrappers, or general interprocedural evaluation. It does not
change punctuation extraction. Existing direct-field observation remains valid.

## Helper-borne method entry and shared method names (#19010)

A changed private function that integration tests reach only through a
same-file assertion helper's receiver call, `fn assert_match(req: &Req, v:
u32) { assert!(req.matches(v), "no {}", v) }`, then the public method
`Req::matches` and private free functions below it, read `no_static_path`
with the `rust_integration_public_api_path_unresolved` limitation. Three
independent causes are closed, all reach-only and all fail-closed. The
relation is the one the same call written in the test body gets. A lent
plain assertion is capped to a weak relational check, so the helper route
alone never yields `exposed`. A receiver typed in the test body as exactly
the method's own type (cause 3) reads what it would read if no other type
shared the method name, which can be `weakly_exposed` under an exact
assertion on a forwarded result.

1. **Reach-only helper credit** (`facts/test_helpers.rs`,
   `reach_only_credit`). An integration-target `Production` helper whose
   assertions are plain `assert!` or `assert_ne!` lent
   nothing, because only `assert_eq!` is copied from such a helper
   (RIPR-SPEC-0114 and RIPR-SPEC-0155 keep the named limitation witness and
   the harness `.contains()` oracle from being rewritten). Now the
   receiver-method calls inside the operands such an assertion checks (its
   condition or compared values, never a message argument or another
   statement on its line, and nothing when the macro names the same method
   outside those operands too; `ident.name(..)`
   with a plain-identifier receiver, every mention of the name on the line a
   method call) are lent to the calling test with the helper's own line,
   together with those assertions with any exact kind and strength capped to
   a weak relational check, so a lent assertion is never above what the same
   `assert!` reads as in the test body. The helper's free calls, path calls,
   call-result and field-path receivers, calls outside an assertion and every
   other oracle stay refused; every earlier refusal (other file, `cfg`,
   `async`, a closure in the helper, a non-unique or shadowed or
   path-called helper, a `use` or `cfg` in the test) is unchanged because the
   credit sits behind the same admission gate. A `CfgTestModule` helper and an
   `assert_eq!` helper are unchanged.
2. **Receiver typed in the helper body**
   (`helper_transfer/helper_borne.rs`, `owner_pin::helper_receiver_named_type`).
   A method-entry call whose line lies outside the test's span is typed from
   the one same-file free, non-generic helper that holds the line and that the
   test calls by name, never from the test body (a test `let req = Req {..}`
   cannot type a helper parameter named `req`). The receiver is a `let` the
   helper binds to the type's constructor as in a test body, or a parameter
   declared exactly `T`, `&T` or `&mut T` where `T` resolves, through the same
   import, alias, shadow and one-workspace-type checks, to the entry method's
   impl type. A generic, `impl Trait` or `dyn` parameter, a type imported
   from another crate, an unresolved type and a rebound name decline. The
   #8999 route reads the helper the same way (`helper_borne_method_entry`:
   the helper's parameters take part in the plain-receiver reading, the
   data-type import binding and the shadow check). The helper adds no hop:
   the call is the test's own, so the chain stays inside `MAX_HELPER_HOPS`.
3. **Unique for the resolved impl type** (`helper_transfer.rs`,
   `inherent_method_unique_for_type_name`). A method name another type's
   inherent method shares is no longer a uniqueness stop for an inherent
   method entry when exactly one function of that name is an inherent method
   of the entry's impl type, every other function of the name is an inherent
   method of a different type, and the workspace declares one type of that
   name. The climb above such a method (`resolve_chain`, `method_hop`) binds
   only a caller whose receiver parameter is declared exactly that type; the
   free-call, qualified and `self.` routes, which read the callee by name,
   are not used. A free function or trait method of the name, a second
   inherent method of the same type and a type name two modules declare keep
   the uniqueness stop. A caller whose receiver is not declared as that type
   is refused at its call site, and the finding stays `no_static_path`: a
   receiver call that only shares the bare name never entered the uniqueness
   abstention (#7270). In the test-side entry
   routes the receiver must be typed as the entry's type before the shared
   name is accepted: `test_calls_method_entry` keeps #18017's
   `inherent_entry_type_is_unambiguous` gate and types the receiver, a
   helper-borne one included, through `receivers_are_entry_type_for_call`.
   When a callee has
   several callers, a caller whose chain enters through such a method counts
   as reached only by a test call whose receiver is typed as that method's own
   type (`tests_call_any`), so two callers entered through two types'
   `matches` are told apart by the receiver; a test that enters both stays
   ambiguous and declines.

Known limits (recorded under #18352, not widened here): the import guards read
what the existing receiver readers read; a multi-line `use` or a glob import
of a foreign crate's same-named type is as weak as it is for a receiver
written in the test body. A chain prefix with a module-qualified hop still
uses only the strict #8999 route below, and a type name that two files
declare (a test-only `struct VersionReq` beside the library's, with a
`cfg`-selected import) is refused as ambiguous, so a crate with those
features keeps `no_static_path` and the 0118 limitation (the pinned `semver`
external case is such a crate).

## A public inherent method entry and a module-qualified hop (#8999)

A changed private helper (`matches_caret`) that integration tests reach only
through a public method (`req.matches(&version)`) read "no test is seen
calling the helper": the chain entry is a method, not a free function, and the
hop into the helper layer is spelled `eval::matches_req(..)`, a path-qualified
call that name identity alone does not bind (#3296 review B1). Two additions
close that gap, both reach-only and both fail-closed:

- **Module-qualified hop.** A hop whose caller spells the call
  `<qualifier>::<callee>(..)` binds when the callee is the one function of its
  name, a module-level `fn` with a body, caller and callee both items of the
  same package's library (composing under that package's `src/lib.rs` — the
  root package's or a workspace member's, #20001 — no `#[path]` remap,
  every module segment declared exactly once in that package; a same-named
  module in another member neither satisfies nor ambiguates the path), the caller mentions the name exactly
  once, and the qualifier (`crate::`, `self::`, `super::` or a child module of
  the caller's module; no import, crate alias, type alias, generic parameter,
  local declaration or item expansion can rebind a bare first segment) resolves to the callee's module path. An import or
  declaration inside an inline module that does not hold the caller binds names
  only there, so `mod tests { use super::*; }` does not refuse the hop.
  Anything else keeps the
  "not statically splittable" stop. The bound hop carries the same positional
  arguments as a direct call.
- **Inherent method entry.** A test relates to the helper as
  `helper_owner_call` when it calls a hop caller that is a plain inherent
  method taking `self` (not a `fmt` owner, which keeps its own route) on a
  receiver the established receiver rules bind to the impl's self type (a
  struct literal or a `let` annotated with the type). Constructor calls and
  `Type::method(..)` paths remain unbound on this route. The
  method's name must be defined exactly once in the index (or be the one
  inherent method of that name for its impl type, #19010), every hop from the
  helper up through that method must be an identity-bound non-macro call (a macro-argument hop
  carries reach only), the test must be in the owner's package, and the test
  must not rebind the type (a same-named type in its module scope or an
  out-of-line parent module, or a `use .. as Type` rename).

- **Own-library hop from an integration-test helper (#8387).** A same-file
  helper of an integration test (`fn t(p: &str) -> Hir {
  pkg::hir::translate(p).unwrap() }`) binds as a hop when its call is spelled
  exactly `<crate>::<module path of the callee>::<callee>(..)` with `<crate>`
  the root manifest's library identifier. The callee is the one function of
  its name, a body-carrying free function of the root package's library; the
  caller is a free function, not a registered test, in a test-crate root of
  the root package (`tests/<name>.rs` or `tests/<name>/main.rs`); the caller
  mentions the callee name exactly once and invokes no unestablished macro;
  and nothing in the caller's file or body can rebind the crate name (the
  same authority that reads a test's own crate-qualified entry call). Another
  crate name, a shorter, longer or `::`-led path, a second mention, a
  workspace member, and a package name that `[lib] name` replaces keep the
  "not statically splittable" stop. The hop is reach only: it carries the
  module-qualified provenance, so it forwards no result and a finding cannot
  become `exposed` through it. A callee that a second reached caller also
  enters keeps the multi-caller stop when either caller is test code.

The receiver name must resolve through the shared call-identity authority to
one nongeneric declared struct, enum or union in the method impl's own module. The
own-package library declaration path and the test's import must be established;
foreign unrenamed imports, sibling namesakes, aliases, generic self types and
unreadable or generated bindings decline. Qualified type references and
constructor calls in the test decline even beside a genuine unused import.
Method sites must use a plain ASCII receiver name bound by a distinct top-level
`let` with a direct record literal or a whole bare type annotation, taking the
value rather than a reference pattern. The inherent method must take `&self`;
the shared owner-pin prelude-method veto also applies. Visible imports must name
unique unconditional data declarations in the owner's module, without competing
declarations or imports. Source attributes must satisfy the shared source-item
preservation rule (with the built-in `#[test]` admitted) widened by the entry
allow-list (#19134). The widened list admits, wherever the attribute sits, a
derive whose every path is a std builtin (`Clone`, `Copy`, `Debug`, `Default`,
`PartialEq`, `Eq`, `PartialOrd`, `Ord`, `Hash`, bare or `core::`/`std::`
qualified), and the built-in attributes `non_exhaustive`, `track_caller`,
`repr(..)`, `inline`, `cold`, `must_use` and `automatically_derived`. These are
read as item-preserving by name, so the names must be the compiler's own:

- A built-in attribute needs no binding check. rustc rejects a use of one
  beside a same-named macro in scope (E0659), so a crate that compiles reads
  `#[inline]` as the built-in.
- `derive` and the derivable trait names are prelude macros that an import can
  rebind to a procedural macro, which may emit a trait carrying the entry
  method. A derive is admitted only when no indexed file binds `derive`, one of
  the nine trait names or the path roots `std` and `core` to anything this scan
  cannot show is std's own item: a `use` leaf that binds one of those names
  unless it is the unrenamed std item itself (`use std::fmt::Debug;`,
  `use core::hash::{Hash, Hasher};`), an `extern crate` that binds one or
  renames a crate to `std`/`core`, a `mod std` or `mod core`, a
  `#[macro_use] extern crate` (also under `cfg_attr`) of a crate other than
  `std` and `core`, or a `Cargo.toml` above an indexed file that keys a
  dependency as `std` or `core` (`core = { package = ".." }`). A `use` whose
  path holds anything but plain ASCII identifiers (a comment between its
  tokens, a non-ASCII segment) counts as such a binding, because the scan
  cannot say what it binds. This derive scan covers every indexed file,
  including benches, examples and other tests that could not reach the
  deriving crate; that is wider than needed and only ever declines. (The
  macro scans under "Other targets" below are separate and are narrowed.)
  A nearest manifest that cannot be read or parsed decides nothing here. The deriving file must
  also hold no foreign glob import, one rooted outside `std`, `core`, `crate`,
  `self`, `super`, a module declared beside the import and the package the root
  manifest names (that name counts only while no indexed file spells
  `proc_macro_derive`, #20447). A glob of the workspace's own is admitted only
  while no indexed file holds a foreign glob it could relay. A derive that a
  glob brings in unseen does not compile: the compiler calls its name ambiguous
  with the standard one (E0659). A file with no syntax
  tree, or an index with no workspace root to read manifests from, declines.
  A derive spelled with a leading `::`, or spelled or imported through
  `alloc::`, declines.
  Named limit, shared with the assertion-root reading this manifest check
  reuses: a dependency keyed under another name whose library target is itself
  named `core` or `std` is not seen.

Custom derives, any unknown (proc-macro) attribute, a `cfg_attr` introducing
anything outside the list, `path` and `macro_use` still decline. A plain `cfg`
declines except directly on an out-of-line module declaration
(`#[cfg(feature = "serde")] mod serde;`): compiled or not, that module is
another file, it cannot define the entry type's inherent method a second time,
and a trait it declares reaches a call only through an import the test file's
own checks read. A `cfg` on an inline module, on any other item, or as an inner
attribute declines. An ancestor `cfg_attr` of the declaration (for example
`#![cfg_attr(docsrs, feature(doc_cfg))]` or
`#![cfg_attr(not(feature = "std"), no_std)]`) declines only when it can gate or
remap the item; a plain `cfg` ancestor declines. A sibling `extern crate NAME
[as ALIAS];` declines only when the name it binds equals the entry type's, or
when its attributes mention `macro_use` (directly or under `cfg_attr`). A test-file import is admitted beyond the owner's
data types only when it cannot bind the entry type's name and cannot bring a
trait carrying the entry method into scope: a non-glob import rooted at `std`,
`core` or `alloc` (not rebound locally) of a module, function, constant, known std
data type, or a listed std trait whose methods exclude the entry method
(`Hash`, `Hasher`, `BuildHasher`, `Display`, `Debug`), with or without a
non-`_` rename. Foreign imports, an import that binds the entry type's name
(including by rename), `as _`, block-scoped imports, unresolved imports and
local trait declarations decline.

A glob import declines, even beside an explicit import of the type: the
receiver is typed by value, so an imported trait method taking `self` would be
probed before the inherent `&self` method. One glob form is admitted (#19134):
`use crate::NAME::*` or `use self::NAME::*` at the root scope of an
integration-test crate root file, where `mod NAME;` in that file resolves to
exactly one indexed file and that file can supply neither a trait nor the entry
type's name. It must parse, and declare no trait, no module, no `extern crate`,
no macro, no item-position macro call, no `include!`-family call, no `use` with
a visibility and no item of the entry type's name at any depth, under
attributes of the list above only. Its private imports are not visible to the
parent's glob. A glob of the library, of a dependency, of a deeper path, in any
other scope, or in a file that is not the sole root of its test crate declines.

Receiver bindings (#19134). A receiver is a plain top-level `let` of the test
body (or an established helper parameter) whose name no other pattern in the
body binds. A `for`, `match`, `if let`, `while let`, tuple or nested `let` that
does not bind the receiver's name therefore leaves the route open, and any
pattern that binds it again declines, as does a closure. A `let`, `for` or
`match` inside macro arguments is not in the syntax tree, so its binders cannot
be read and it declines.

Other targets (#19134). The macro-rebinding scan behind the receiver route
reads only the files that can be compiled into a crate with the test file: those
whose resolved module ancestry shares a crate root with it, plus every file
whose ancestry is unresolved. The scan of module declarations behind the entry's
module path, which has no test file to anchor it, skips root-package files
whose path has no `src/` directory component. A bench, an example, a fuzz
target or a build script is its own crate, so its `macro_rules!`, imports and
item-position macro calls (`criterion_group!`, `fuzz_target!`) cannot bind a
name in the test's crate or declare a library module. Both narrowings are off
(every indexed file is read, as before) when the package holds a `#[path]`
remap, an `include!`, a module mounted from outside its directory or a
remapped test module, and the first also when the test file's own ancestry is
unresolved.

Default-build view of test sources (#19134 row 6). A crate can keep a second
type of the entry type's name in a test module that only a custom `cfg`
compiles (`#![cfg(test_node_semver)]` in `tests/node/mod.rs`), with the test
file's imports switched on the same `cfg`. Read as text that is two types and
two methods of one name, and every identity check above declines. Before the
index is built, the diff analysis therefore rewrites the sources under `tests/`
(never under `src/`) to what a plain `cargo test` compiles, for the `cfg` names
it can show are off there:

- The name is declared by the package's own `build.rs` with the literal
  `rustc-check-cfg=cfg(NAME)`, and is not a name rustc or common tooling sets
  (`test`, `miri`, `docsrs`, `loom`, `fuzzing` and the like).
- Nothing in the checkout can set it. A build script is a program, so it is
  read only when all of it is readable, by an allow-list: it parses; every
  identifier it spells is a name it declares or one of a short vocabulary
  (control flow, `Option`/`Result`, integer and string types, `env::var`,
  `env::var_os`, `Command::new`, `.arg`, `.output`, string splitting and
  parsing); it has no attribute, no cast, and no macro but `println!`; every
  `println!` takes exactly one plain string literal (no escape, no `{}`
  placeholder, no line break, not a raw string); and the only child process
  is the compiler version probe, `Command::new(NAME)` where `NAME` is
  declared once in the whole script, by `let NAME = env::var_os("RUSTC")..`
  (no `const`, `static`, parameter or second binding of that name), with
  `.arg("--version")` (or `-V`, `-vV`, `--verbose`), no `.env(..)`, and
  captured output. What such a script prints is
  then the list of its literals: none of them is `rustc-cfg=NAME`, and each
  `rustc-cfg` or `rustc-check-cfg` directive has the plain one-name form. A
  script that touches a file, starts another program, builds a string to
  print, or uses any name outside the vocabulary decides nothing. The
  manifest parses, names no `build` path, has no build dependencies and no
  `rustflags` key in any spelling. No `.cargo/config.toml` or `.cargo/config`
  sits at the package directory or above it inside the analysis root. A
  `rust-toolchain` or `rust-toolchain.toml` there is accepted only as a
  channel pin: the file parses to one `[toolchain]` table whose keys are
  `channel` (a plain release name), `components`, `targets` and `profile`,
  or, for the legacy file name, it is one bare release name. A `path` key in
  any spelling, a bare compiler directory, another key or a file that does
  not parse decides nothing (a checked-in compiler can add `--cfg` itself).
  A `Cargo.toml` above the package inside the analysis root (a workspace
  root, whose profiles Cargo uses) parses and spells no `rustflags` key.
  Each of these files is read both as the analysed snapshot holds it and as
  the working tree holds it, and every reading must pass, so a local edit
  cannot decide what the committed build compiles; a link or a directory in
  place of one of them decides nothing. A name in the compiler's `target_`
  family is never custom, whatever the build script declares.
  Above the analysis root, Cargo keeps reading (#19993): when the root is
  inside a git work tree, every directory strictly above it up to and
  including the work-tree top (the nearest ancestor with a `.git` entry) is
  read from the working tree, never past it. There a `Cargo.toml` spells no
  `rustflags` key, a toolchain file only pins a channel, and a
  `.cargo/config.toml` or `.cargo/config` parses, spells no `rustflags` key
  and holds only tables that leave the compiler and its flags alone:
  `alias`, `net`, `http`, `registry`, `registries`, `source`, `term`,
  `cargo-new`, `credential-alias`; `build` with only `jobs`, `target-dir`,
  `incremental` or `dep-info-basedir`; `target.<triple or cfg>` with only
  `linker`, `runner` or `ar` (a `<links>` override table can print
  `rustc-cfg`); and `env` naming no `RUST*` or `CARGO*` variable. Inside
  the analysis root any cargo configuration still decides nothing.
  Named limit: files past the work-tree top (or above a root outside any
  work tree), a cargo run from a subdirectory holding its own
  `.cargo/config.toml`, the user's own cargo configuration and an exported
  `RUSTFLAGS` are the caller's environment and are not read.
- The name is read nowhere the view does not cover. No library, binary, bench
  or example source of the package spells it, and every test source that
  spells it is rewritten completely: after the rewrite the name appears in no
  code text. A `cfg_attr`, a `cfg!(..)`, a gate another atom still decides, a
  decided-off gate on a field, variant, statement or match arm, or a decided
  inner attribute below the file level each drop the name for the whole
  package.

With such a name off, a file whose inner `#![cfg(..)]` is false becomes blank,
an item under an outer `#[cfg(..)]` that is false becomes blank, and a
`#[cfg(..)]` that is true is removed from its item. Only spaces replace ASCII
text, so every remaining line and column keeps its position; a region holding
a wider character is not rewritten, which drops the name. Every later reading
(type and method uniqueness, imports, test discovery) then sees one build.

This is a reading of the default build and says so here: a build that passes
`--cfg NAME` through `RUSTFLAGS`, a cargo config past the work-tree top or an
environment variable compiles the other code, where these tests call the twin
type and do not reach the owner. That configuration is outside what the
analysis describes, as a non-default feature set already is. Not covered: a
declaration in `[lints.rust] unexpected_cfgs`, names declared with values, and
a gate that sits only on the module declaration (`#[cfg(NAME)] mod node;`):
the declaration is removed but the module file's text is kept, so its twin
type still counts and the route declines.

The view is per package: a workspace member's test sources are rewritten on
the same terms, with the authority files read from the member's directory up
to the analysis root. The inherent method entry it serves reaches a member
on the same terms as the root package, because the module-qualified hop
binds between items of the caller's own package library; a member's test
that reaches a helper through `Type::method` and `module::helper(..)`
relates as `helper_owner_call` with or without the view (#19992, #20001).
A module path that names a same-named module of a different member stays
unrelated: the hop, the module-path readers and the entry-type binding all
read the caller's own package and its own library root and `[lib]` name.
The same package reading applies to a bare wrapper chain, so a member's
finding reads as the same crate's would as a root package. That includes
`exposed` when the wrapper forwards the result and the test pins it exactly
(`assert_eq!(tally::heavy(5), 15)` through `heavy(count) = weight(count)`);
a broad assertion (`tally::heavy(5) > 0`) stays `weakly_exposed` in both.
A free-function entry relates its tests to an owner in the entry's own
package, whether the test spells the crate path (`ledger::heavy(5)`) or
imports the entry (`use ledger::heavy; heavy(5)`). When the chain crosses into
another package (`ledger::heavy` calling `tally::weight`), the only result read
across that step is a comparison's boundary input, and only a changed comparison
relates that way. The entry may spell the crate (`tally::weight(count)`,
RIPR-SPEC-0407) or import the owner and call it bare (`weight(count)`). An edit
beside the comparison (`!flag && a > 1` to `flag && a > 1`, `&&` to `||`, an added
`&& flag`) leaves every comparison as it was and does not count as changing one.
Negating a comparison does. A condition that did not change at all keeps its
predicate reading, so swapped arms on its line are still read. Any other
change, a condition that compares nothing (`if open`) included, keeps
`rust_integration_public_api_path_unresolved` rather than reporting the test's
exact assertion as missing. This holds for an entry in the root package and in
a member (#20001, #20139).
Local item bindings, field/path suffixes, inline/parenthesized receivers, non-ASCII identifiers, nested,
closure, destructuring and later shadow bindings remain unestablished. The receiver route permits only unrebound bare standard assertion and `vec!`
macros; pattern macros and stringified tokens establish no reach. Qualified-hop
callers with any macro invocation decline. These checks share the helper-transfer
macro binding and invocation authority, with a narrower entry allowlist.
This bounded route intentionally does not infer factory return types or re-export
chains. Non-ASCII qualified helper paths decline without slicing inside UTF-8.

A chain prefix containing a module-qualified hop uses only these stricter
method-entry rules. Ordinary direct/self-method forwarders retain the separate
rule in examples 10 and 11; that route cannot restore a refused qualified
entry. A qualified hop above a tested lower entry does not change that lower
entry's authority. The qualified-hop provenance refuses effect-target
propagation; the existing bare-call effect rule cannot restore it.

**Result forwarding through a qualified tail (#5330).** A module-qualified hop
forwards its callee's result only when the caller's whole tail is exactly the
qualified call as spelled (`pub fn is_big(v: u32) -> bool { eval::big(v) }`,
`crate::eval::big(v)`, `self::eval::big(v)`), under the same tail rule and
rebinding, `return`, `?` and opaque-macro refusals as a bare-name direct hop.
Identity is the qualified route's resolution above, so the qualified tail
proves no less than the bare `big(v)` tail that already forwards. A tail that
contains the call but is not exactly it (`!eval::big(v)`,
`eval::big(v) || v > 5`, a wrapping call) forwards nothing. The #8387
integration-test helper hop records no qualifier and stays reach only.

Otherwise this is reach only: where a qualified hop does not forward, the
helper's result is not shown to reach the test's assertion, so findings remain
below `exposed`; the version-requirement example reads `infection_unknown`
with `helper_result_not_forwarded`.
Named limit: the reach route does not look at how a hop uses the callee; a
call inside a loop, a branch or a `match` arm still reads as reached because
the chain records one call site and no control-flow condition. That is
acceptable because only a hop whose tail is exactly the call forwards a
result, and such a tail has no loop, branch or arm around the call.

## A method that delegates to the free function of its own name (#5330)

`pub fn min_version(&self) -> Option<Version> { eval::min_version(self) }`
gives the changed `pub(crate)` function and its public entry one name. The
name-keyed chain stopped as ambiguous, so integration tests calling
`req.min_version()` related to nothing. The two cannot be confused at either
end: the method spells the free function's module path, and a method call can
never run a free function. The hop is read by identity
(`qualified_hop::namesake_method_delegation`), both for the changed function
itself and for a private function the walk reaches below it. All of:

- the free function is a module-level `fn` of its package's library, private
  to its crate;
- every other function of its name is an inherent method taking `self`, or
  lives in a plain integration-test file;
- exactly one production function calls the name other than by method syntax,
  and it is one of those methods. A declaration of the name (another type's
  `fn min_version`) is not a call;
- that method hands out the call's value on every run: the call, or a method
  chain or `?` on it, is the body's tail expression or a `return` statement of
  the body itself. A call under a branch, loop, closure, nested block or macro,
  one bound to a `let` or passed as an argument, one after a `return`, `?` or
  macro, and a body holding an attribute all decline. So does a call whose own
  arguments hold a `return` or `?` (`eval::min_version(self.guard()?)`) outside
  a closure, nested `fn` or `async` block: the argument can leave the method
  before the function runs (#23032). The method's layout does not matter;
- the call resolves to the function by the module-qualified hop rules above.

**Read only when nothing else reaches.** The edge is added only when no test
reaches the changed function without it. Where a test does, the finding is
exactly the one without the edge and the test behind the method is not listed,
as a test behind a free wrapper is not listed beside a direct caller. So a test
entering through the method never adds its assertions to another test's.

The test relates only by the #8999 inherent method entry, on a typed receiver,
with the method additionally required to be the one inherent function of its
name on its impl type and no trait or unplaced function of the name anywhere.
The hop is **reach only**: it forwards no result, even when the method's tail
is exactly the call, so a finding cannot become `exposed` through it. Several
readers of a test's calls still identify a callee by name and cannot separate
the method from the function. For the same reason propagation through this edge
alone is at most unknown, and the constant-return and tier evaluations do not
run over its tests.

**Factory-typed receivers.** For an entry that delegates to the function of its
own name, and no other entry, the route also types a receiver bound
by a bare call of a test factory (`let r = req("^1");`) whose declared return
type is spelled exactly as the entry's impl type, when that name binds the type
in the factory's own file. The factory is either the one top-level `fn` of that
name in the test's file, or the helper of a mounted module
(`tests/util/mod.rs`) admitted by the sibling-module rule of #5334. A generic
or `async` factory, a `cfg` gate, a parameter or local of the same name, a
`use` of the name and any other return spelling (an alias, `Option<T>`, `&T`)
leave the receiver untyped. The test file need not import the type, because the
factory's file names it; the test file's traits and imports must still leave
the method alone. This types the receiver for relation only.

## An associated-function entry, the standard `FromStr` hop and a sibling-module test helper (#5334)

semver's `dot` edit read `no_static_path` although `tests/test_version.rs`
catches it at runtime: the test calls `version("1.2.3")`, a helper in
`tests/util/mod.rs` that is `Version::parse(text).unwrap()`; `Version::parse`
is `Version::from_str(text)`; and the one `impl FromStr for Version` calls
`dot`. Three edges had no route; each is reach only (the hops are marked
reach-only, so no forwarding or binding rule reads them) and fail-closed:

- **Associated-function entry.** A test relates as `helper_owner_call` when
  it spells `Type::name(..)` for a chain hop that is an inherent associated
  function without `self`. The path is exactly the one type segment (a
  longer path such as `other::Type::name(..)` beside an import of the type is
  another function and refuses), and it must settle on the entry
  through the shared owner-call identity (`text_calls_only_owner`: a method
  site, a bare call and a path naming another impl refuse), the test's type
  name must bind to the entry's data type by the lexical authority the
  receiver entry uses (`binds_assoc_entry_type`: the type imported unrenamed,
  no rebinding, no `as _`, no trait declared in the file). An inherent
  associated item is chosen before any trait item on a `Type::name` path, so a
  plain, unconditional, non-glob import of another name leaves the path
  alone, but an import of the type's own name, a conditional import and any
  glob import that is not provably free of traits and types refuse
  (`use std::collections::*;` and `use the_crate::*;` both refuse). The entry
  must be the one inherent function of its name on a once-declared type with no
  trait, trait impl or unplaced function of that name, and an integration test
  never reaches a private entry. The import root of the path (the package
  name) is read only when the package manifest leaves it unambiguous: it sets
  no `[lib] name` apart from the normalised package name, no dependency table
  (`dependencies`, `dev-dependencies`, `build-dependencies` or a `[target.*]`
  table) holds a key equal to the root, and the manifest is readable, in the
  analysed snapshot and in the working tree alike.
  Otherwise `use sv::Version;` may name another crate (`sv = { package =
  "other" }`) and the route refuses.
- **Standard `FromStr` hop.** The climb above `from_str` is typed by the impl
  type, not the name five impls share. The callee is typed only when it is
  the `from_str` of the one plain `impl FromStr for T` of std's trait (the
  `str::parse` dispatch's authority, #5334) and no inherent `from_str` could
  be `T`'s: every inherent `from_str` of the workspace sits on a self type
  that is a plain identifier declared exactly once by a `struct`, `enum` or
  `union`, by no `type` item and by no `.. as NAME` rename anywhere in the
  workspace, and is not `T`; `r#from_str` is the same name. An inherent
  `from_str` on `T`
  itself, on a path spelling (`impl crate::T`), on a generic, on an alias in
  any file (`type V = T; impl V { fn from_str }`, an alias chain, a `pub`
  alias) or on a renamed import therefore stops the chain, because
  `T::from_str(..)` would then run it. The caller binds only when it is a
  production method of an `impl T` block that calls `T::from_str(..)` or
  `Self::from_str(..)` exactly once with no macro and no item in the body (no
  `use`, `struct`, `enum`, `union`, `type`, `trait`, `mod`, `impl`, `fn`,
  `const`, `static`, `extern` or `macro_rules`; a call inside a nested item is
  not a call of the enclosing function) and no import of the type's name in
  its file. A caller whose every call of the name is a method call or a path
  through another once-declared type is not a caller of the typed function.
- **Helper with a `fn` of its own (#20607).** A same-file assertion helper that
  declares a nested `fn` still lends its owner call and its assertions when
  every nested `fn` is parsed and its body holds no call, method call, macro,
  closure or item. A call by a nested name is not lent, and neither is an
  assertion whose compared operands or condition name one: `assert_eq!(same(
  gate(x)), want)` pins `same`. A nested name in the failure message does not
  matter. Any other nested `fn`, one made by a macro, and a nested `fn` in a
  helper that invokes a closure parameter keep the helper refused.
  This relates the test. Pairing the caller's boundary value with the lent
  assertion (#6482) still needs a helper without a nested `fn`.
- **Sibling-module test helper.** The same-file helper credit never lends a
  helper of another file. A test in a test-crate root `tests/<file>.rs`
  relates through a bare call of a helper that is a top-level, visible,
  `cfg`-free free `fn` of the one module file (`tests/<m>.rs` xor
  `tests/<m>/mod.rs`) the root mounts with an attribute-free out-of-line
  `mod <m>;`, when the whole file has exactly one glob import and it is
  `crate::<m>::*` or `self::<m>::*`, no item or import of the file is named
  like the helper, and nothing shadows the call. The helper's visibility is
  `pub`, `pub(crate)` or `pub(super)`; `pub(self)` and `pub(in ..)` refuse.
  Neither the test file nor the helper file may carry an attribute that can
  make its items dead (an `#[ignore]` test, a `#[cfg(..)]` item or statement, an
  inner `#![cfg(..)]` on the root): the liveness reading of the spelled
  associated-function route, shared so both routes decline the same tests.
  Neither file may hold an `extern crate` item: `extern crate other as sv;` at
  the test-crate root rebinds the import root for the helper's module while
  the manifest key says nothing. The
  helper's own hop spells `Type::name(..)` for a public associated function
  with the helper body free of items (above) and binds the type in the
  helper's file by the same identity as a test's.
- **A private production caller that a test helper shares a name with
  (#15932).** A plain integration test cannot name a function its crate does
  not export, so its call of a name that is a lone private production function
  (and the only non-test-target definition of the name) is a test helper's and
  does not make that function a reached caller of the chain. The rule may let a
  chain progress to a real relation (the mirror's `comparator` helper no longer
  hides the genuine chain through the public API). Invariant: when the rule
  changed a decision and no test is related, the finding is exactly the
  reading without the rule (the chain is resolved again with the rule off), so
  it never turns an honest abstention into a verdict; a public owner, a name
  with two production definitions and a unit test never take the rule.

Named limits (each keeps its reading, none is claimed as covered):

- Dead code stays a lexical imprecision shared with the free-function walk:
  `if false { .. }`, an uncalled closure, code after `return` or `panic!`, a
  `while false` and an unpolled `async` block still count as a call. A
  call that sits in a nested item is not that (refused above).
- Only the first helper caller stands: when several callers of the entry are
  reached through reach-only hops, the first in source order is the witness and
  tests through the others stay unrelated (under-relates, never binds a
  value); a body that calls the name twice is refused, not read.
- A crate-qualified spelling of the entry (`the_crate::Type::name(..)`) is
  unsupported: only the one type segment is read, because nothing here
  establishes what a longer path names. A test that spells the entry both
  ways (one plain `Type::name(..)` call and one with a longer path) is
  refused whole (under-relates).
- Named-import (`use crate::util::version;`) and qualified (`util::version(..)`)
  helper calls are unsupported; so is any `as Type` rename of the entry type,
  which disables the type identity for that type, and a free-function caller
  of `from_str`.
- Refused although the test runs the owner (under-relates): a macro call in
  the helper body (`format!`, `vec!`), a `'static` lifetime in a hop body
  (read as the `static` item keyword), a `#[should_panic]` test, a
  `::core::str::FromStr` or renamed (`FromStr as Parse`) spelling of the trait.
  A `type $name = ..;` inside a macro body is an alias of unknown name, so a
  workspace that has one and also has any inherent `from_str` refuses the
  standard `FromStr` hop.
- A related test that was linked only by a name token before can leave the
  list once a call-shaped relation exists for the owner; the real chain a
  dropped test takes (for semver, `req(..)` through `VersionReq::parse` and
  `comparator`) is not followed here.
- Accepted but unmentioned forms: a call inside a closure of the helper or of
  `parse` is accepted (the closure may never run), as are the other dead-code
  forms above.

None of these raises a class by itself: a chain of these hops reads
`infection_unknown` or the ordinary class the relation yields. The cross-file
helper hop is read by the test-crate-root shape only; helpers reached by
named imports, qualified calls (`util::version(..)`), nested modules or
`#[path]` remaps keep their previous reading.
Controls: `crates/ripr/tests/assoc_fn_entry_chain_reach.rs`.

## A test that calls `T::from_str(..)` (#20723)

bytesize's private `mul_decimal` is called by `from_str` of `impl FromStr for
ByteSize`. A test running `ByteSize::from_str(..)` runs the changed line, yet
the finding read "No test is seen calling `mul_decimal`": the chain climbed to
`from_str`, but no test related to that entry. A test relates as
`helper_owner_call` when it spells `T::from_str(..)` and that `from_str` is a
chain entry. This is reach only; the finding reads what the same helper reads
below a free public caller.

The entry is admitted only when all of these hold:

- it is the `from_str` of the one plain `impl FromStr for T` of std's trait,
  with no inherent `from_str` that could be `T`'s (the standard-impl authority
  of the section above);
- no trait declaration and no other trait's impl in the workspace names a
  method `from_str`, since a test importing that trait would run it;
- `T` is the one unconditional, non-generic `struct`, `enum` or `union` of its
  name, in the library of the test's package; it may be declared in another
  module than the impl;
- the impl and the type sit in library files whose attributes are
  item-preserving, apart from a plain `#[cfg(..)]` on an unrelated item, and
  neither the `from_str` nor the type is gated;
- the impl's file has no item-position macro, and no `macro_rules!` in the
  workspace writes a `from_str`;
- the test binds `T` by the lexical authority of the associated-function entry.
  `use super::*;` in an inline test module of the impl's own file also binds it
  when the impl and `T`'s declaration are both outside every inline module of
  that file.

Limits kept: `T::from_str` in an inline test module of a file that imports `T`
from another module stays unrelated (the parent-module declaration reads as a
possible shadow), and `.parse::<T>()` does not enter this route.

Controls: `crates/ripr/tests/from_str_entry_helper_reach.rs`.

## Relation to RIPR-SPEC-0114

The 0114 transitive-reach walk is **lexical** (name-match only) and
stays fail-closed: it names a candidate path and never changes the
classification. The 0159 transfer is a different, stronger relation —
typed callee identity, workspace-complete uniqueness, and exact
argument binding — and only that relation relates tests and carries
values. A chain the typed relation cannot fully resolve keeps the 0114
limitation unchanged, except the #7080 uniqueness-only case: when a
  test calls the ambiguous entry, classification becomes `static_unknown`
instead of leaving a false `no_static_path` for 0114 to annotate.
Reach on that rewritten finding is `unknown` and the stop reason is
`helper_identity_unresolved` (#7272).

## Required Evidence

- The reproduction flip (helper-owned probe: `reach no` + limitation
  hint -> `reach yes` with both exact oracles related through the
  chain) and the removal experiment: with the relation branch disabled
  the reproduction regresses to the limitation-hint state.
- Authority unit tests: one-hop resolution with arguments, non-unique
  callee stop, incomplete-workspace stop, recursion stop, multi-caller
  stop, entry-hop test reach, helper return evaluation (identity tail
  evaluates; non-identity closure fails closed).
- `rust_constructor_field_wrong_field_observer` re-blessed and its
  corpus expectation graduated (`no_static_path` ->
  `propagation_unknown`): its chain is genuinely resolvable under the
  typed conditions, so the test legitimately relates while
  `must_not_promote` and every repair guard stay intact.
  `rust_transitive_reach_positive` keeps its SPEC-0114 pin exactly: a
  second same-name `inner` makes the callee non-unique, the typed
  transfer refuses, tests call the unique wrapper `outer` rather than
  `inner`, and the lexical-walk limitation stays the pinned
  `no_static_path` outcome. A test that instead calls the non-unique
  entry reads `static_unknown` naming that entry (#7080).
- The fixture corpus: one-hop positive/negative with exact tests,
  bounded multi-hop, the fail-closed controls (same-name helper in
  another module, computed argument, wrong-sink assertion).
- Golden blast radius measured; `cargo xtask goldens check` and
  `cargo xtask dogfood` green otherwise.

## Required guards

- Call reach alone never establishes propagation or discrimination:
  the oracle still has to observe the sink through the ordinary
  evidence stages.
- A chain that stops keeps the pre-#3296 output exactly (the 0114
  limitation remains), except a non-predicate probe whose chain-edge
  argument cannot bind, which abstains as `infection_unknown` (example 9,
  #9889), and except a uniqueness-only stop that a test
  actually enters, which abstains as `static_unknown` naming the
  ambiguous function (#7080) rather than claiming no test reaches the
  owner. That finding's reach stage is `unknown` and its stop reason
  names callee-identity (`helper_identity_unresolved`), not a missing
  probe shape (#7272).
- The workspace-completeness gate is mandatory: a partial index never
  transfers (a same-named function in an unindexed file would make the
  name falsely unique).
- No cross-crate, trait/dyn/function-pointer, macro, or loop transfer
  in V1; those edges stop by name.

## Acceptance Examples

1. Accept: `test -> classify(" x") -> is_word_start(input, 0)` — the
   helper-owned probe relates to the test, its oracles connect, and its
   operands evaluate with `input = " x"`.
2. Accept: a comparison operand that is a unique helper call evaluates
   through a simple binding-tail return.
3. Reject: relating through a non-unique callee.
4. Reject: relating through a method call site (`gauge.span_of(input)`)
   in a hop's callee position; a test's receiver-call entry into a method
   forwarder (`pool.grow(4)`) is the separate rule in examples 10 and 11.
5. Reject: relating through a path-qualified call site whose qualifier
   is not shown to name the callee's own module (`meter::reach_of(input)`
   where `meter` is imported, or names another module). A qualifier that
   resolves to the one callee's module binds (#8999).
6. Reject: relating through a partial index.
7. Reject: relating through recursion.
8. Reject: relating through multiple callers.
9. A computed argument stops the value/row transfer (named edge) while
   the reach relation may still hold — the call chain is genuinely
   reachable; only the exact values stop.
   A non-predicate probe (return value, match arm, field) reached only
   through the chain then reads `infection_unknown`, not a gap, when a
   chain-edge argument cannot bind: anything but a strict literal, the
   caller's own parameter text, or `self.<tuple index>`. That covers
   method calls (`input.trim()`), locals, named constants, negative
   literals and prefix forms (`&input`, `*input`), and abstains wholesale
   (#9889). The trade-off is precision: `&input`, `.clone()` and
   constants abstain although the value is knowable.
10. Accept: a method forwarder that hands the owner's result back unchanged,
    called with a receiver by an integration test that pins the boundary row
    (`forwarder-hop-forwarded-hit`: `pool.grow(4)` asserted `Ok(false)` for
    `grow` forwarding `self.try_grow(wanted)`). The verdict is `exposed`.
11. Reject: a forwarder that drops the owner's result
    (`forwarder-hop-swallowed-result`, `propagation_unknown`), a forwarder
    name shared with another type's method whose test calls the other one
    (`forwarder-hop-name-collision`), and an owner name with two candidates
    where the test calls the forwarder of the unchanged one
    (`forwarder-hop-multi-candidate`): none is credited. A forwarder named
    like a std method (`len`, `insert`, `is_empty`, `next`) is entered only by
    a receiver built as the owner's own type, never by the std receiver
    (`helper_wrapper_reach`, `forwarder_method_named_like_a_std_method_*`).
12. Accept: a forwarder `self.try_dock(wanted).unwrap_or_else(die)` where `die`
    is the one workspace function whose body is `panic!`, with a test pinning
    `dock(4)` (`forwarder-hop-unwrap-diverging-handler`). The verdict is
    `exposed`.
13. Reject: a forwarder that collapses the result with `.is_ok()`
    (`forwarder-hop-unwrap-is-ok-tail`), a substituting or closure handler, a
    non-diverging, conditional, ambiguous, module-qualified, shadowed or
    external handler: none is credited
    (`helper_wrapper_reach`, `unwrap_tail_*`).
14. Accept: an entry `plus_one(x)` returning `plus_one_inner(x) + 1`, with
    an integer owner, called by an integration test that pins `plus_one(5)`
    to `11` (`free-call-offset-plus`, `free-call-offset-minus`). The verdict
    is `exposed`.
15. Reject: an entry that clamps the owner's result (`.min(10)`), swallows it
    (`let _ = inner(x); 10`) or takes the callee as a parameter
    (`fn passed_in(x, shift: fn(i64) -> i64)`): none is credited
    (`free-call-clamped-tail`, `free-call-swallowed-owner`,
    `free-call-parameter-shadow`; `free_call_return_pin`).
16. Accept: an entry `plus_one(x)` returning `plus_one_inner(x) + 1`, or an
    entry `tiers::bumped(x)` returning `bumped_inner(x) + 2` in a child
    module, called by an integration test that pins `crate_pin::plus_one(5)`
    or `crate_pin::tiers::bumped(3)` with no `use` (`qualified-pin-root-entry`,
    `qualified-pin-module-entry`). The verdict is `exposed`.
17. Reject: the same qualified pin when the entry swallows the owner's result,
    the test declares, imports, globs or macro-defines a module of the crate's
    name, or two modules declare the entry's name
    (`qualified-pin-swallowed-owner`, `qualified-pin-local-module-shadow`,
    `qualified-pin-glob-shadow`, `qualified-pin-macro-shadow`,
    `qualified-pin-twin-entry`; `crate_qualified_free_call_pin`): none is
    credited.

## Test Mapping

`crates/ripr/tests/concat_literal_return.rs` covers direct and forwarded
literal returns and opaque or shadowed macro refusals.

`crates/ripr/src/analysis/classify/helper_transfer/tests.rs`;
`crates/ripr/src/analysis/classifier/tests.rs` (`given_helper_chain_refused_for_non_unique_entry_when_tests_call_it_then_static_unknown`,
`given_helper_chain_refused_for_non_unique_callee_when_tests_call_a_unique_wrapper_then_no_static_path`,
`given_helper_chain_refused_for_non_unique_entry_when_tests_only_call_a_receiver_then_no_static_path`,
`assert_uniqueness_unknown_identity_stage`);
`crates/ripr/src/output/human/explain/tests.rs` (`helper_identity_unresolved_explain_uses_domain_describe`);
`analysis/classify/related_tests.rs` (the `HelperOwnerCall` relation
branch); `analysis/classify/activation.rs` (transferred rows and the
call operand); fixtures `helper_chain_{one_hop,multi_hop,controls}`;
`crates/ripr/tests/helper_wrapper_reach.rs` (relation precedence, hop
propagation stop, rebinding stop);
`crates/ripr/tests/receiver_reach/method_helper_reach.rs` (#5352 method hops: public
entry credit, smoke/wrong-owner/variable-receiver controls, the
wrong-receiver tail-forwarding control, the #8633 review controls
(transformed tail, self-computed expectation, projected entry value,
foreign-qualified entry, nested comparison, imported constructor), and the
unselected `match_arm` control);
`crates/ripr/tests/helper_wrapper_reach.rs` (`forwarder_method_*`: the method
entry credit and its swallowed, transformed, shared-name, two-candidate,
shadowed, path-call, unwrap-tail (including shadowed-name, other-module, other-file and custom-type controls), std-receiver, unestablished-receiver, same-named-type, root-package-member, external-trait-impl,
`#[cfg(test)]`, no-self, macro-hop and other-package controls);
`crates/ripr/tests/free_call_return_pin.rs` (the free-call entry pin and its
offset, type, name-binding, scope, test-form and trait-entry controls);
`crates/ripr/tests/crate_qualified_free_call_pin.rs` (the qualified free-call
entry pin: crate-root and child-module positives, and the swallowed,
reshaped, non-pinning-test, rebound-crate-name, duplicated-name, wrong-module,
trait-entry and cfg-variant controls);
`crates/ripr/tests/chain_entry_line_reach.rs` (#23587 line reach at the entry
pin: pins that leave before the changed line, and the shapes that stay
credited);
`crates/ripr/tests/crate_qualified_entry_reach.rs` (own-crate qualified
entry call, `[lib] name` and hyphen spellings, and each refusal above).
`crates/ripr/tests/helper_wrapper_reach.rs` (qualified effect refusal and lower
forwarder preservation), `crates/ripr/src/analysis/classify/helper_transfer/tests.rs::method_entry_checks_only_the_prefix_the_test_enters`;
fixture `rust_qualified_helper_effect_reach` and its honesty-corpus rows;
`crates/ripr/tests/pub_api_method_entry_reach.rs` (#8999 public inherent
method entry through a module-qualified hop: typed-receiver positives, and the
untyped/constructor-factory, `str::matches`, second-method, foreign/renamed
imports, foreign UFCS, sibling namesakes, crate/type aliases and Unicode
qualifier refusals; the class stays below `exposed`);
`crates/ripr/tests/namesake_method_delegation.rs` (#5330 method delegating to
the function of its own name: constructed, factory, assertion-helper,
mounted-module-factory, unimported-type, one-line, `return`, reshaped,
other-type-declaration and helper-below positives, all below `exposed`; the
beside-a-unit-test controls that keep the unit test's class; and the
other-type, trait, factory-type, shadowed-factory, two-caller, free-rival and
conditional-call refusals);
`crates/ripr/tests/assoc_fn_entry_chain_reach.rs` (#5334 associated-function
entry, standard `FromStr` hop and sibling-module helper: the semver-shaped and
direct positives, and the method-call, alias, missing-import, trait-function,
cfg-twin, private-entry, inherent `from_str`, second standard impl, workspace
`FromStr` trait, other-type call, invisible helper, nested glob, shadowing
helper, attributed and inline module and foreign helper-type refusals; the
alias-, path- and generic-hidden inherent `from_str`, renamed package/library,
nested-item, ignored/cfg-gated/inner-cfg, non-`pub(super)` visibility and
private-name-rule controls; the class stays `infection_unknown`, below
`exposed`);
`crates/ripr/tests/own_crate_test_helper_hop.rs` (#8387 own-library hop from an
integration-test helper: the imported baseline, the qualified,
public-wrapper and unrelated-import positives, the below-`exposed` bound, and
the other-crate, wrong-path, rebound-name, second-mention, opaque-macro and
`[lib] name` refusals);
`crates/ripr/src/analysis/classify/helper_transfer/qualified_hop/tests.rs` (the qualifier
resolution, each decline and the imports of another inline module);
`crates/ripr/tests/module_qualified_hop_forwarding.rs` (#5330 qualified tail
forwarding: the bare baseline, the `eval::`, `crate::eval::` and
`self::eval::` positives, the #21087 unit-test spellings and their
same-named wrapper and wrapper-side glob refusals, the reshaped and wrapped tail refusals and the
non-unique callee refusal); fixtures
`rust_module_qualified_hop_forwards_result`,
`rust_module_qualified_hop_test_module_glob`,
`rust_same_file_super_path_entry`,
`rust_module_qualified_hop_same_named_helper_control` and
`rust_module_qualified_hop_reshaped_result_not_credited` with their
honesty-corpus rows; corpus cases `spec-b-0159-path-qualified-call-site` (accept shape of
example 5) and `spec-b-0159-path-qualified-imported-module` (reject shape).
`crates/ripr/tests/computed_edge_argument_fold.rs` (computed chain-edge argument:
single- and two-hop positives, and the unfoldable-expression, rebound,
narrow/generic type, non-literal input, two-call and macro refusals) and
`crates/ripr/src/analysis/classify/argument_fold/tests.rs` (`folded_hop_argument`); corpus case
`tokens-add-fee-integration-api`.
`crates/ripr/tests/helper_wrapper_reach.rs`
(`free_owner_sharing_its_name_with_an_associated_fn_is_not_entered_by_a_type_qualified_call`,
`shared_name_owner_keeps_its_reach_when_the_test_call_targets_it`) and
`helper_transfer.rs::tests::uniqueness_stop_on_the_owner_does_not_credit_a_qualified_sibling`
(#18921: the uniqueness stop on the changed owner's own name, with its bare-call,
targeting-call, sibling-type, unknown-context, receiver, module-path and type-alias controls).

## Non-Goals

- No scanner-state or loop evaluation, no recursive-positive support,
  no trait/dyn/function-pointer/macro/FFI transfer (named V1 stops;
  scanner transitions remain a #3296 remainder).
- No cross-function predicate transfer: a helper-owned probe still
  names its own body's predicates; the caller's predicate on the
  helper call evaluates only when it is the probe's comparison
  operand.
- No propagation claim beyond the existing owner-local machinery and the exact
  one-hop primitive field observation described above.

## Implementation Mapping

- `crates/ripr/src/analysis/classify/propagation_witness.rs` — bounded literal `concat!`
  return evaluation and direct witness; `analysis/classifier/finding.rs`
  removes the macro opacity reason only for the admitted return.

- `crates/ripr/src/analysis/classify/helper_transfer.rs` — the authority.
- `crates/ripr/src/analysis/classify/related_tests.rs` — the relation branch.
- `crates/ripr/src/analysis/classify/helper_transfer/qualified_hop.rs` — the module-qualified
  hop (#8999); `analysis/classify/related_tests.rs` `method_entry_hops` and
  `calls_helper_method_entry` — the inherent method entry (#8999).
- `crates/ripr/src/analysis/classify/helper_transfer/own_crate_test_hop.rs` — the own-library
  hop from an integration-test helper (#8387).
- `crates/ripr/src/analysis/classify/helper_transfer/assoc_hop.rs` — the typed
  associated-function and standard `FromStr` hops and the test-helper hop;
  `related_tests.rs` `assoc_entry_hops` and `related_tests/module_helper.rs` —
  the entry and sibling-module helper relations (#5334).
- `crates/ripr/src/analysis/classify/activation.rs` — transferred rows, call operands.
- `crates/ripr/src/analysis/classify/context.rs` — the chain on `ProbeContext`.
- `crates/ripr/src/analysis/classifier/evidence.rs` — the hop-propagation stop
  (`helper_result_not_forwarded`) and the chain-edge infection abstention,
  with `analysis/classify/activation.rs` (`chain_row_transfer_stop`).
- `crates/ripr/src/analysis/classifier.rs` (`withhold_helper_uniqueness_as_unknown`) —
  uniqueness-only class rewrite, reach identity stage, and
  `helper_identity_unresolved` (#7080 / #7272).
- `crates/ripr-contract/src/domain/probe.rs` — `StopReason::HelperIdentityUnresolved`.
- `crates/ripr/src/output/human/explain.rs` — ADR 0019 gloss via `describe()`.

## Metrics

No new metric; helper-owned probes with resolvable chains move from
`no_static_path` to the ordinary reachable classes in existing counts.
