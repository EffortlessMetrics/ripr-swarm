import { Ledger as Book } from "../src/ledger-named";

test("named constructor import preserves the decorated result", () => {
  expect(new Book().total(3)).toBe(6);
});
