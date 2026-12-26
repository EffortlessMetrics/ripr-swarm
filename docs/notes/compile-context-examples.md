# Compile-context fixture examples

These are in-memory declarations for the [shared design](compile-context-identity.md).
The first example fixes the source path, owner, probe and all unlisted fields
within each pair. Each row describes two interpretations of the same bytes.
The strings stand in for producer-supplied structured fields.

| Physical source and owner | First build | Second build | Evidence confined to first build |
| --- | --- | --- | --- |
| Native `include/limit.h::limit` containing `#if FAST` | `a.c` includes the header with `FAST=1` | `b.c` includes it with `FAST=0` | Test binding to the fast return branch |
| Apple `Shared/Clock.swift::Clock.now` containing `#if os(iOS)` | Clock target, iOS SDK, device | Clock target, macOS SDK, desktop | iOS-specific call observed by a device test |
| .NET `Shared/Clock.cs::Clock.Now` containing `#if NET8_0` | Clock.csproj, Debug, net8.0 | Same project/configuration, net48 | Assertion on the net8.0 implementation |
| JVM `shared/Limit.java::Limit.value` reads `Config.DEFAULT` | server/main, generated Config from server schema | server/integrationTest, generated Config from integration schema | Test of the main variant's generated default |

Run from the repository root with the pinned Rust toolchain. Rustdoc runs the
design examples only. All four ecosystems are represented by data.

```sh
rustdoc --test --edition 2024 docs/notes/compile-context-examples.md
```

## One path and symbol, two owners and two probes

Index facts for both interpretations. Looking up the second probe must never
retrieve the first probe's observation. Reinserting the first identical row
has one entry for that interpretation. The final two pairs isolate the source
set and generated binding so that changing either alone must split identity.

```rust
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Slice {
    target: &'static str,
    unit: &'static str,
    defines: &'static str,
    generated_binding: &'static str,
}
let base = Slice { target: "default", unit: "main", defines: "", generated_binding: "" };
let a = Slice { unit: "a.c", defines: "FAST=1", ..base };
let b = Slice { unit: "b.c", defines: "FAST=0", ..base };
let jvm = Slice { generated_binding: "Config<-server.proto", ..base };
let integration = Slice { unit: "integrationTest", generated_binding: "Config<-it.proto", ..base };
let pairs = [
    ("include/limit.h", "limit", a, b),
    ("include/limit.h", "limit", a, Slice { defines: "FAST=0", ..a }),
    ("Shared/Clock.swift", "Clock.now", Slice { target: "iOS/device", ..base },
     Slice { target: "macOS/desktop", ..base }),
    ("Shared/Clock.cs", "Clock.Now", Slice { target: "Debug/net8.0", ..base },
     Slice { target: "Debug/net48", ..base }),
    ("shared/Limit.java", "Limit.value", jvm, integration),
    ("shared/Limit.java", "Limit.value", jvm, Slice { unit: "integrationTest", ..jvm }),
    ("shared/Limit.java", "Limit.value", jvm, Slice { generated_binding: "Config<-it.proto", ..jvm }),
];
for (path, symbol, left, right) in pairs {
    let owner = |slice| (path, symbol, slice);
    let probe = |slice| (owner(slice), "return_value");
    let mut observations = BTreeMap::new();
    observations.insert(probe(left), Some("first build's exact assertion"));
    assert_eq!(observations.get(&probe(right)), None);
    observations.insert(probe(right), None);
    observations.insert(probe(left), Some("first build's exact assertion"));
    assert_eq!(observations.len(), 2);
    assert_ne!(owner(left), owner(right));
    assert_eq!(observations[&probe(right)], None);
    assert_eq!(observations[&probe(left)], Some("first build's exact assertion"));
}
```

## Missing declaration and changed generated input

Model a query for absence across a requested set. The harness takes a negative
reach witness as a separate fixture input. The same header and symbol remain
readable when the compilation database is removed. A missing context therefore
has a syntax locator and an unknown reach answer. For the JVM pair, keep the
source, logical generated binding and discovery keys fixed, then change the
observed input identity for one member. Its sibling remains independently usable.

```rust
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Answer { Unknown(&'static str), AbsentWithinRequestedScope }
#[derive(Clone, Copy)]
struct Fact { captured: &'static str, negative_reach_witness: bool }
fn absence(requested: &[&str], closed: bool, observations: &BTreeMap<&str, Fact>,
           live_inputs: &BTreeMap<&str, &str>) -> Answer {
    if !closed || requested.is_empty() {
        return Answer::Unknown("context enumeration incomplete");
    }
    for key in requested {
        let Some(row) = observations.get(key) else { return Answer::Unknown("missing context") };
        if live_inputs.get(key) != Some(&row.captured) { return Answer::Unknown("stale context") }
        if !row.negative_reach_witness { return Answer::Unknown("relation unexamined") }
    }
    Answer::AbsentWithinRequestedScope
}
let negative = Fact { captured: "db:1", negative_reach_witness: true };
let mut native = BTreeMap::from([("a.c/FAST=1", negative)]);
let mut inputs = BTreeMap::from([("a.c/FAST=1", "db:1")]);
let selected = ["a.c/FAST=1"];
assert_eq!(absence(&selected, true, &native, &inputs), Answer::AbsentWithinRequestedScope);
let physical_source = "#if FAST\ninline int limit(void) { return 8; }\n#endif";
let locator = ("include/limit.h", physical_source.find("limit").unwrap());
inputs.clear(); // compilation database is missing at reuse
assert_eq!(absence(&selected, true, &native, &inputs), Answer::Unknown("stale context"));
native.clear(); // fresh scan has syntax only, no other context producer
let reach = absence(&selected, true, &native, &inputs);
let native_limit = match reach {
    Answer::Unknown("missing context") => Some("native_compile_command_missing"),
    _ => None,
};
assert_eq!(&physical_source[locator.1..locator.1 + 5], "limit");
assert_eq!(native_limit, Some("native_compile_command_missing"));
assert_eq!(reach, Answer::Unknown("missing context"));
assert_eq!(absence(&[], false, &native, &inputs), Answer::Unknown("context enumeration incomplete"));
assert_eq!(absence(&[], true, &native, &inputs), Answer::Unknown("context enumeration incomplete"));

let members = ["server/main", "server/integrationTest"];
let mut jvm = BTreeMap::from([
    (members[0], Fact { captured: "server-schema:1", ..negative }),
    (members[1], Fact { captured: "it-schema:1", ..negative }),
]);
let mut schemas = BTreeMap::from([(members[0], "server-schema:1"), (members[1], "it-schema:1")]);
assert_eq!(absence(&members, true, &jvm, &schemas), Answer::AbsentWithinRequestedScope);
assert_eq!(absence(&members, false, &jvm, &schemas), Answer::Unknown("context enumeration incomplete"));
schemas.insert(members[1], "it-schema:2");
assert_eq!(absence(&members, true, &jvm, &schemas), Answer::Unknown("stale context"));
assert_eq!(absence(&members[..1], true, &jvm, &schemas), Answer::AbsentWithinRequestedScope);
jvm.insert(members[1], Fact { captured: "it-schema:2", negative_reach_witness: false });
assert_eq!(absence(&members, true, &jvm, &schemas), Answer::Unknown("relation unexamined"));
jvm.remove(members[1]);
assert_eq!(absence(&members, true, &jvm, &schemas), Answer::Unknown("missing context"));
```
