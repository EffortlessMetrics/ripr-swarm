# RIPR-SPEC-0243 addendum: a build folder that a script names

A test import whose file does not exist is build output when a package script
names the folder or the JavaScript file it writes there: `tsc --outDir libesm`,
`babel src --out-dir es`, `esbuild --outfile=bundle/app.js`. ripr does not tie
it to a source file. A finding with no related test then says which script
wrote the output, as it does for `dist/`.

`tsc` with a plain `--outDir` writes JavaScript below that folder only, so it
does not stand against a source found for another folder. A path with a
variable, or `--outDir .`, names no folder.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/build_output/scripts.rs`
  (`BuildScripts::naming`, `compiler_effect`)
- `crates/ripr/src/analysis/language/typescript/build_output.rs`
  (`BuildOutputLayouts::locate`)
