<!-- section: Fixed -->
- **TypeScript**: tests that load a build folder which only a package script names (`tsc --outDir libesm`) are now reported as tests of build output, with the script's name, instead of silently reading as "no test path". A second `tsc --outDir dist-esm` no longer keeps tests of `dist/` from being tied to their source. (#23663)
