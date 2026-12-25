import { expect, test } from "vitest";
import { serialize } from "../src/serialize";

test("appends the note", () => {
  expect(serialize("a", "b", { note: "; Path=/x" })).toBe("a=b; Path=/x");
});
