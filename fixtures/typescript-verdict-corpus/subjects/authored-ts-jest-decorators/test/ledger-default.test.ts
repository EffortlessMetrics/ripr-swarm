import Book from "../src/ledger-default";

test("default constructor import preserves the decorated result", () => {
  expect(new Book().total(3)).toBe(6);
});
