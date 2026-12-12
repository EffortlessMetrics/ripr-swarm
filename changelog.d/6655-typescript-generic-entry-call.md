<!-- section: Fixed -->
- TypeScript preview: a test call with explicit type arguments outside an
  assertion (`create<State>()(...)`, `createStore<T>(init)`) now counts as a
  call in `.ts`/`.tsx`/`.mts`/`.cts` test files, so a module-private
  implementation behind an exported dispatcher relates to that test instead
  of reading `no_static_path`. When no test reaches such an owner, the next
  step names the exports that reach it instead of asking for a call of the
  private function (#6655).
