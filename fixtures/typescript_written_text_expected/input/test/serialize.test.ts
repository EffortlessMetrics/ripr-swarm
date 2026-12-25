import { expect, test } from "vitest";
import { serialize } from "../src/serialize";

test("writes the path", () => {
  expect(serialize("a", "b", { path: "/x" })).toBe("a=b; Path=/x");
});
