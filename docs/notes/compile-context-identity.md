# Which build does this source fact describe?

A header can declare the same function at the same span in two translation
units while a macro gives that function different behavior. A test observing
one version supplies evidence for that version only. This design for
[#16600](https://github.com/EffortlessMetrics/ripr-swarm/issues/16600) defines
how a future producer can carry both versions through a shared consumer. The
examples exercise the proposed join independently of language adapters.

## Existing owners

| Question | Existing authority | Where the new distinction belongs |
| --- | --- | --- |
| Which project, package, file role and test environment? | [ProjectFactsV1, SourceUnitFactV1 and TestEnvironmentFactV1](../../crates/ripr-contract/src/domain/project_facts.rs) | Reference a project/source row and, when applicable, an environment row. The [project digest](../../crates/ripr/src/analysis/workspace/project_facts_digest.rs) seals project facts. Its source list sorts by path and its dependency keys name inputs. Neither identifies one interpretation of a shared file. |
| Which changed expression and owner? | [Probe, ProbeId, SymbolId and SourceCurrentness](../../crates/ripr-contract/src/domain/probe.rs), [identity registry](../identity/REGISTRY.md) | Qualify the producer's source, owner and probe identities before joining. Candidate-current source can still have stale build inputs. A line is a locator. |
| Which relation, stage or discriminator? | [BehaviorEvidenceWitnessV1](../../crates/ripr/src/analysis/witness/mod.rs) and [LanguageWitnessProjectionV1](../../crates/ripr/src/analysis/witness/language_projection.rs) | Attach the qualified subject and endpoints before projecting a witness. Retain the producer, native extension and first unresolved edge. The witness's input currentness and subject set describe the invocation. An invocation can contain several contexts. |
| Which cached facts can be reused? | FactCurrentnessV1 dependency keys and [LSP analysis input identity](../../crates/ripr/src/lsp/input_identity.rs) | Resolve named dependencies to captured identities and compare them on reuse. The session identity already tracks manifest, lockfile, config, analyzer and schema inputs. A matching session alone cannot supply a missing per-context binding. |

The ecosystem owns interpretation of compile declarations. The shared layer
consumes the native [translation unit and compile context](../specs/RIPR-SPEC-0399-native-family-evidence-contract.md),
[Apple target/platform](../specs/RIPR-SPEC-0395-apple-shared-project-swift-objective-c-evidence-contracts.md),
[.NET project/configuration/TFM](../specs/RIPR-SPEC-0393-dotnet-shared-project-and-language-evidence-contracts.md)
or [JVM module/source set/variant](../specs/RIPR-SPEC-0394-jvm-shared-build-and-separate-language-evidence-contracts.md).
A captured export or checked-in declaration can supply these facts within its
declared scope. Passive analysis reads such inputs. Any step that requires a
build, generator, compiler, test runner or executable manifest leaves an
unresolved dependency.

## Proposed keys and joins

Use a versioned companion record. Field names below describe the contract of a
future producer. An existing serialized artifact without a context can still
supply its original evidence within its original contract.

```text
source_ref     = (portable repository, project/package id, physical source row)
context_key    = (context schema, producer namespace and semantic generation,
                  source_ref, wire language and mode, module and source set,
                  target/platform, build configuration, defines and features,
                  native context identity, generated-input bindings)
owner_key      = (context_key, native qualified owner and signature)
probe_key      = (owner_key, native probe identity and behavior family)
input_stamp    = (producer/config schema generations, sorted dependency keys
                  with their observed identities, source-side content identity)
fact_instance  = (qualified subject, fact kind and native fact id, input_stamp)
```

A file-level fact uses `(source_ref, context_key)` as its qualified subject.
An evidence edge names its source and destination fact instances, stage and
native relation identity. An environment or test case can have a distinct
context of its own. Require the producer's current binding between the exact
test and production contexts before crossing them. A registered language
boundary retains its existing edge authority. Package, symbol, or target
co-membership supplies no such binding.

Encode tagged, length-delimited fields or structured versioned values before
digesting. Keep language-defined case, ordered compiler arguments, include
search order, classpath and flag precedence wherever order changes meaning.
Sort only sets/maps whose semantics permit it. Preserve explicit undefinition,
known empty, inapplicable and unresolved separately. Use repository-relative
locators and producer-scoped external identities. Unknown semantics prevent
admission of the affected key. A hash can index the canonical record. A
conflicting record under an existing key must surface a conflict.

Generated-input bindings name the logical output, generator/config identity
and upstream inputs. The stamp binds their versions or content digests and the
observed output bytes. Keep the physical file's authored/generated role and
its source map separately: an authored file may depend on a generated header.
A generated owner can claim an authored location only through a current mapped
span. A missing mapping limits that particular claim.

## Selection, currentness and absence

Keep membership, completeness and freshness separately. Record the requested
scope, admitted context keys, unresolved candidates/reasons and enumeration
basis (closed within the named scope, open or truncated).

| Observation | Permitted result |
| --- | --- |
| Exact single context | Use facts whose keys and required stamps match for that context. Exact selection alone supplies no relation. |
| Bounded multi-context | For an explicitly enumerated closed set, retain one row per key. A summary names its member keys and quantifier. An existential witness names its supporting member. A universal claim needs independent evidence for every member. |
| Context multiplicity unresolved | Report known members locally and the remaining candidates or open bound. A selection of one among several possibilities stays unresolved until an authoritative selector binds it. |
| Stale | A changed, missing or unverifiable dependency prevents reuse. Record the old stamp and changed keys. Recompute affected owners, probes and dependent witnesses, including membership when its discovery inputs moved. Preserve rows with independent matching dependencies. |
| Missing | Preserve independently observable physical span, source spelling and syntax supported in the known language mode. Record the missing input and the first affected semantic edge as unknown. With unresolved parsing mode, limit fallback to bytes/locations. |
| Contradictory | Incompatible declarations for the same supposed slice or incompatible facts with identical keys/stamps carry both provenance references and a typed conflict. Withhold the disputed binding pending reconciliation. Legitimate distinct configurations each keep their own key. |

For example, a missing compilation database with no other admitted context
yields `native_compile_command_missing`. A current spelling of a function in
a header still supports a source locator. Its active branch, owner binding,
test relation and absence of a path are unknown. If an older captured context
exists, retain it as stale evidence. A legacy artifact without build context
carries the same limitation for a new context-sensitive query.

An absence across contexts requires a nonempty closed scope, current admitted
instances for every requested member, and independent negative reach evidence
from the existing relation authority for each member. A complete inventory
with no examined relations, an unexamined member or any open remainder leaves
absence unknown. This rule constrains consumption of evidence. It grants no
classification authority to the context record.

[Executable fixture examples and replay command](compile-context-examples.md)
