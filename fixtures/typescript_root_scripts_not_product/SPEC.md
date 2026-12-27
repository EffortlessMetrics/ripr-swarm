# Fixture: typescript_root_scripts_not_product

Spec: RIPR-SPEC-0082

Additional contract: #17404.

## Given

A JavaScript build helper sits under the repository-root `scripts/`
directory, the react-hook-form `scripts/rollup/createRollupConfig.js` shape.
A rollup build runs it; no test imports it. The changed line picks the
output extension for non-ESM builds.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The changed file is skipped as a finding subject, and the excluded-path
limitation names it and says the adapter skips the root `scripts/`
directory. No finding tells the user to add a test for the build helper.

## Must Not

- Report `no_static_path` with "add a test" advice for a root build script.
- Present the skipped file as analyzed, or the empty result as clean.
- Skip a nested `scripts/` directory (`src/scripts/`), which can hold shipped
  code (pinned by the contract unit test
  `root_scripts_directory_is_non_product_but_nested_and_near_misses_are_source`).
