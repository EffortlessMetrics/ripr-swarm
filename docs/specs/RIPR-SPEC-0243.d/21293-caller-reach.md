# RIPR-SPEC-0243 addendum: a function that tested code leads to is unknown

**Rule 21b-2, after rule 21b (#21293).** The related-test graph follows a caller
only over steps it can name. When it relates no test to a changed top-level
function, and no unresolved import seems to name it, ripr walks back from the
function over every top-level declaration whose code names it (as a value, a
callback, a call or a member of an object literal), then over whatever names
that declaration, through imports, `require`, re-exports and barrels. When the
walk meets a file with an asserting test that uses one of those declarations,
the finding reads `static_unknown` with reach, observation and discrimination
unknown, and names the test file and the declaration it uses. A file named after
the changed module is preferred. A use in a type is no use, and neither is a
name that a parameter or local of the same declaration hides. A method of a
class or object counts when a test takes it from the class or object itself,
from a value made from it (`s = new S()`, `s = make()`, `s = module.get(S)`,
`const { s } = setup()`), or from a parameter or loop variable where the test or
the code around the tests names the class. The same name on another object, as
in `repo.save` or `new Map().get`, does not count, nor on what a method of the
made value returns; what a method of the class or object itself returns does
(`S.create().save()`). Code on the way is read the same, but there no parameter
counts. A member that its module writes again at top level (`util.f = g`,
`S.prototype.f = g`, `Object.assign(util, { f: g })`) leads where `g` does,
unless `g` or a value made before it uses the old one; other spellings, as `{ f,
...over }`, leave the old one in place. One that is new, as `f.size = g`, is a
member of `f`. An export beside `export *` hides the same name behind it.
Another name of a function (`const f = g as T`) is one too. All that a `setup()`
returns counts as made from the class. React calls the methods of a component
class itself, so `<App />` and `createElement(App)` use all instance members of
a class that extends `Component` or `PureComponent`, or whose `render` returns
an element; so does an element of a top-level value that is `memo(App)` or
another call handed the class. A component that code takes from an object or a
parameter first (`const { App } = m`), or wraps inside a function, is not
followed. Any other use of the class, such as `new App()`, `App.label()`,
`instanceof App` or a route `{ component: App }`, uses none of them this way, a
subclass has to render for itself, and a test file that spies on any method of
the class does not count. A declaration of the test file itself, such as
`function Probe() { useLabel("a") }`, counts when the file's tests use it, also
for the changed function's own name; the finding then names it. A value that the
test file gets by calling the changed function (`const r = width(1)`), under
this or another name, is left to the related-test graph. When only a default
export as a whole leads to the function, as with `export default create(deps)`,
the test file has to use that export itself, as in `lib(1)` or `mount(Lib)`:
`lib.parse()` runs one member, and which member leads to the function is not
known. Nearly every test of a package uses its entry, so a use of the entry's
whole default export does not count for a function behind a further module:
`ky(url)` says nothing about one helper deep inside. The entry is a script file
named `index`, `main` or `mod`, or one that only tests import; a re-export is no
further module. A test file does not count when it mocks a module on the way or
replaces a name on the way with `spyOn`, `replaceProperty`, `stub`,
`mock.method` or `s.save = vi.fn()` (on any object: the name alone is compared),
or when ripr reads no assertion directly in any of its tests, as with only
`waitFor(() => { expect(..) })` or supertest's `.expect(200)`. A module that
writes `module.exports` twice exports nothing here; of two writes of `exports.a`
the last counts, and `module.exports = ..` drops those before it. A member set
on the object of another module (`module.exports = base; module.exports.a = f`)
leaves nothing exported here. These tests do not count either, in the spellings
listed here:

- one that never runs: `skip` or `todo` in its call or its suite's, `xit` and
  the like, the option `{ skip: true }`, or a body that starts with `t.skip()`;
- one that asserts nothing. A name with `expect`, `assert`, `should`, `check` or
  `verify` in it, a `throw` or a word for an error, a parameter of the test (a
  row of an `each` or `for` table is none), something bound around the test that
  it calls, and a helper of its file, of a package, of a module that throws or
  asserts itself or of an unknown global all count as an assertion;
- one that only looks at a function on the way: `expect(persist).toBeDefined()`,
  `expect(s.save).toHaveBeenCalled()`, `s.save.mockReturnValue(1)`,
  `expect(api.persist).toBeTypeOf("function")`, `expect(persist).to.exist`,
  `assert.ok(persist)`, `persist.length` or `expectTypeOf(persist(1))`.
  `expect(persist).toThrow()` calls it and counts;
- one that checks no error, when a step on the way stands only in a `throw` or
  is a function that does nothing but throw, and no later step has a `catch` or
  hands the function to other code, as in `attempt(() => run(n))`. `toThrow`,
  `rejects`, a `catch`, a `status` and the helpers above look for an error,
  except a module that merely throws.

Code around the tests, such as a hook or a suite, counts. A test that a sibling
`it.only` excludes, `it.skipIf(true)` and a renamed `it.skip` still count,
although they do not run. So does a caller that never reaches the function,
because the walk reads no conditions. So does a function that returns an object,
whichever member the test calls, a class whose member under a computed name, as
`[Symbol.iterator]`, uses the function, and a subclass that overrides what an
inherited method calls, or that a test body declares.

A changed method or constructor starts from its class (#21371) and is followed
in the same way: `Ky.create(..)`, `new Ky(..)`, `ky.fetch()` on a value made from
the class, `this.create(..)` in the class itself. What a constructor or a field
calls on `this` is used by `new Ky(..)`. A plain mention, as in `value instanceof
Ky`, leads nowhere. The finding keeps `no_static_path` when a file on the way may
put something else in the place of a followed method: a subclass or field with
that name, an assignment, a string that names it in a call such as `spyOn`, or,
in the test file and the file of the changed method, any object with a member of
that name.

A test that calls the changed method itself, on an object that no other rule
follows, is named in the same way (#22994): a variable that gets a second object
(`a = new A(1)`), one that a hook sets again or clears, a property of an object
literal (`s.a.m(5)`), an element of a list, the parameter of a callback given to
a function of the test file that makes the object (`run((s) => s.m(5))`). The words are "through an object ripr
does not follow". For a getter or setter, `x.member = ..`, its partner in the
class and a key of `new Known({ member: .. })` or `make({ member: .. })` put
nothing in its place, and neither does a key or a word of that name elsewhere in
the file of the class, unless `Object.defineProperties(..)` or the like takes
it. `expect(x.member)` runs the getter.
Not named is a test file that may get another method: it mocks the module, also
by a path that is not read here, or loads a module that writes the method.
`typeof x.m` runs nothing.

A test file with an asserting test that calls the changed function in a top-level
statement of its own, as immer's suites do with `enableMapSet()`, is named too
(#21371), with the words "outside any test". A statement that passes a function,
as `describe(..)` does, is no such call, and neither is one that passes the
changed function as a value.

Some code is not followed, and its function keeps `no_static_path`: a member
picked by a computed name (`formatters[kind]`), one taken from a parameter
(`[s].map((it) => it.save())`), an object used whole (`{ ...base }`),
`module.exports = require("./m")`, a method that only a static block or
`super.save()` in another method calls, a changed method that React calls on a
component class, a dynamic `import()`,
`module.exports.a.b = f`, `exports.a(n)` called inside the module that sets it,
`const app = module.exports = f`, a class component that is made a member of
another (`Card.Item = Item`, `static Item = Item`) or that extends a base of its
own and renders only through `createElement`, `getDerivedStateFromProps`,
`require("./m").a` in place, a statement of a source module that declares
nothing (`app.get("/", ..)`), a `require` inside a hook, a namespace, an object
that a source module makes from the class (`export const s = new S()`), one from
a helper file of the tests, a function of the test file that wraps `s.save(n)`,
and a second way to the function beside one that the test mocks. `const { a } =
require("./m")`, and `m.a` of `const m = require("./m")`, take the member `a` of
the object the module assigns to `module.exports`, and a changed function
written as `exports.a = (n) => ..` is `a` of that module; a named import of an ES
module takes no member of its default export. A method of a class that is one
member of such an object (`module.exports = { S }`) is not followed. The walk
ignores conditions and argument values, so it says only that the code leads
there. The rule relates no test, credits no oracle and offers no repair. A
function no tested declaration leads to, and a walk past 4,000
declarations, 1,500 modules or 200,000 declarations for all changed functions of
a run keep `no_static_path`.
