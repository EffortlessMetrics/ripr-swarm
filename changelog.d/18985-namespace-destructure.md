<!-- section: Fixed -->
- TypeScript and JavaScript tests now link calls through stable destructured
  ES namespace imports, including a literal loop that selects between two
  implementations. A test that reads a destructured module value also
  links to the original export without gaining oracle credit (#18985).
