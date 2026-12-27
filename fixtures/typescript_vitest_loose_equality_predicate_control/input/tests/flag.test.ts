import { test, expect } from "vitest";
import { isKnownFlag } from "../src/flag";

test("isKnownFlag", () => {
  expect(isKnownFlag("no")).toBe(true);
  expect(isKnownFlag(true)).toBe(false);
});
