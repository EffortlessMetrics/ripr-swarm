# RIPR-SPEC-0243 addendum: an imported helper that replaces the changed method

**Withhold rule (#23001).** A helper of the project that a test imports and hands
its object to can replace the changed method on it, so the asserted call runs the
helper's function:

```ts
patch(cart); // test/patch.ts: c.total = () => 2;
expect(cart.total()).toBe(2);
```

The members it replaces count for the tests of the file that calls it, like a
replacement written in that file. The rule can only withhold a relation.

Read in the helper, on a parameter, an alias or a cast of one, or a member below
it:

- an assignment to a member, by name or by a string key;
- `Object.assign`, `Object.defineProperty`, `Object.defineProperties` and
  `Reflect.set`;
- a stub or spy call that names the member. `vi.spyOn(c, "total");` as a
  statement of its own leaves the method running and does not count.

A key or a source object that is a parameter as well is read at the call:
`patch(cart, { total: () => 2 })` replaces `total`, `patch(cart, { n: 0 })` does
not. `Object.assign` from a source ripr cannot list may replace any method. A call
that hands over a literal, or a name that holds only literals, replaces nothing.

The helper is found through named, default, namespace and `require` imports and up
to four re-exports, and one that hands its parameter on is followed. Not read: a
helper that is a member of an exported object or of a class, a parameter taken
apart by a pattern, a key that is neither a literal nor a parameter, and a second
helper file whose own text gives no sign that it writes a member.
