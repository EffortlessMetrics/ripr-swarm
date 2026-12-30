import { expect, test } from "vitest";
import { serialize } from "../src/cookie";

test("adds the flag", () => {
  expect(serialize("a", "b", true)).toBe("a=b; HttpOnly");
});
