import { expect, test } from "vitest";
import { serialize } from "../src/serialize";

test("adds the attribute", () => {
  expect(serialize("a", "b", { httpOnly: true })).toBe("a=b; HttpOnly");
});
