import { test, expect } from "vitest";
import { isKnownPrefix } from "../src/prefix";

test("isKnownPrefix", () => {
  expect(isKnownPrefix("./")).toBe(true);
  expect(isKnownPrefix("...")).toBe(false);
});
