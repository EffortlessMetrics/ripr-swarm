# Fixture: rust_field_collection_wrapped_helper

Spec: RIPR-SPEC-0228

## Given

Both the test and the helper use `Bag::add` to construct a vector.

## When

A test compares the changed field to a helper result that sits inside a
struct-literal field initialiser (`Bag { items: make_bag(20).items }.items`,
`Wrapper { v: .. }.v`) or a turbofish `Ok` wrapper
(`Ok::<_, ()>(make_bag(20)).unwrap().items`), or when both operands carry the
same `format!("{:?}", ..)` or `.as_slice()` wrapper around such a helper
read (#19582), including a wrapped helper read bound to a local first
(`let exp = format!("{:?}", make_bag(20).items);`, #19658), or when the owner-fed
side is a `.len()` read and the expected side reaches the same helper inside a
block, `if` or `match` (#19093). A later assertion in the same test
(`assert!(!c.items.is_empty())`, `assert!(true)`) does not lift either
refusal (#19658), and neither does moving the wrapped comparison into a
same-file test helper the test calls with its receiver
(`check_formatted_against_helper(&c)`, #19658), or passing the helper
result into such a helper as its expected argument
(`check_formatted_against(&c, &make_bag(20).items)`, #20007).

## Then

Deleting the push or changing its payload moves both operands together.
The side-effect finding stays below `exposed`: neither the whole-object
observer nor the field-collection read credits the wrapped helper.

## Must Not

- Credit a wrapped helper result as an independent expected value.
- Credit a `format!`/`.as_slice()` wrapped helper result that is wrapped alike
  on both operands.
- Split an assertion operand at a comma inside a turbofish generic list.
