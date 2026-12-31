# RIPR-SPEC-0243 addendum: objects a test builds in a helper

It follows rule 24 of [RIPR-SPEC-0243](../RIPR-SPEC-0243-typescript-oracle-and-reach-rules.md).

**Rule 24d. A call of a helper that constructs an object reads as the
construction (#23110).** With `const make = () => new Meter(5)` in the test
file, `const m = make()`, `m = make()` and `make().read(10)` read as if
`new Meter(..)` stood there. What the constructor is handed stays unknown. All
of this must hold:

1. the helper is a function declaration that nothing assigns, or a `const`
   bound to an arrow or function expression, and it is not a generator. It may
   stand in a `describe` body;
2. its name is bound once in the block that declares it, nested scopes included;
3. its only `return` is its last statement. It gives `new Meter(..)`, or a
   `const` bound to `new Meter(..)` on which the helper only calls methods;
4. its parameters name the class only in types, and its body names it only
   after `new`, in types and in comments;
5. a call of an `async` helper is awaited where it stands.

Every rule for the direct form then applies: which class the name is in the
test, a mock of its module, and a receiver that is assigned again.

Not read: a helper another file exports, one that returns the object inside
another value (`return { m }`), and one that picks between two classes.
