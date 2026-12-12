<!-- section: Fixed -->
- TypeScript mutation spot-check validation no longer drops a whole Stryker
  report when a mutant's `statusReason` carries a lone UTF-16 surrogate escape;
  isolated surrogates in `source` or `replacement` are still refused (#18225).