# Fixture: typescript_runner_include_composed_config

Spec: RIPR-SPEC-0095

Additional contract: #17866 (review of #17394).

## Given

The same `tzOffset` change and `src/tzOffset/tests.ts` file as `typescript_runner_include_test_file`, but `vitest.config.ts` is `mergeConfig(base, defineConfig({ test: { include: [...] } }))`, and the imported `vitest.shared.ts` excludes `src/tzOffset/**`. Vitest never runs `src/tzOffset/tests.ts`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The composed config adds no test files, because the config it merges may narrow what runs, so `src/tzOffset/tests.ts` stays production code and the change reads `no_static_path`, as it does without the runner-include pass.
The honesty corpus independently rejects promotion, even if the golden report is regenerated.

## Must Not

- Credit a file that a composed runner config names but the merged config excludes.
- Infer a runtime mutation result from static evidence.
