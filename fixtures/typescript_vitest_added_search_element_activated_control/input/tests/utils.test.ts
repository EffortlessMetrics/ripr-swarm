import { test, expect } from "vitest";
import { isRelative } from "../src/utils";

test("isRelative", () => {
  expect(isRelative("./a")).toBe(true);
  expect(isRelative(".../x")).toBe(true);
  expect(isRelative("a")).toBe(false);
});
