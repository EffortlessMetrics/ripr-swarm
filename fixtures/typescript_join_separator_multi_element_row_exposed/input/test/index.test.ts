import { test, expect } from "vitest";
import { joinWords } from "../src/index.ts";

test.each([
  [["foo", "bar"], "foo-bar"],
  [["a"], "a"],
])("%s => %s", (input, expected) => {
  expect(joinWords(input)).toBe(expected);
});
