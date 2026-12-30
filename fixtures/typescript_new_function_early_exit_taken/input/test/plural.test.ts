import { it, expect } from "vitest";
import { plural } from "../src/plural";

it("names the count", () => {
  expect(plural(1)).toBe("one");
});
