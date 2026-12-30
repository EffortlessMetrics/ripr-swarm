# Fixture: typescript_component_renders_component

Spec: RIPR-SPEC-0243

Additional contract: cross-module entries, #20984.

## Given

`Facebook` renders the imported component `Svg`. The test renders `<Facebook />`
and asserts the text exactly. The changed line is the default title in `Svg`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The test relates to `Svg` through `Facebook`. ripr does not follow the element to
the assertion, so the finding is `static_unknown`.

## Must Not

- Say that no test reaches `Svg`.
- Report `exposed`.
