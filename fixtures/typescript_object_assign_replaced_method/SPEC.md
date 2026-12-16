# Fixture: typescript_object_assign_replaced_method

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #19707.

## Given

A class `AppService` has a method `getHello` that returns
`'Hello, World!'`; the change makes it return `'Hello, Earth!'`. The only
test constructs `service = new AppService()`, replaces the method with
`Object.assign(service, { getHello: () => 'Hello, World!' })`, and asserts
`service.getHello()` exactly.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `no_static_path`: the asserted call runs the function the
test copied onto the receiver, not the changed method, so the test is not
related to the changed line (RIPR-SPEC-0243, replaced methods). This is the
reading a direct `service.getHello = ...` assignment or a fabricated
`spyOn` already has.

Separate executed evidence, recorded when the fixture was added
(`node --experimental-strip-types --test`, node 22): the test passes on the
old line and passes on the new line.

The honesty corpus independently rejects promotion to `exposed`, even if
the golden report is regenerated.

## Must Not

- Credit a class-method call on a receiver the test replaced the method on
  with `Object.assign`.
- Infer a runtime mutation result from static evidence.
