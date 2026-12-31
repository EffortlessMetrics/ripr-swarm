<!-- section: Fixed -->
- TypeScript: a test that replaces the changed method through a variable name
  (`for (const name of ['apply']) vi.spyOn(cart, name).mockReturnValue(1)`) is no
  longer credited. A spy on another class, on other members or on `console`
  keeps the credit (#22418).
