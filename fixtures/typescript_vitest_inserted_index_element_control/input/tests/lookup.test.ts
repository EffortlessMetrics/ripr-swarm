import { test, expect } from "vitest";
import { position } from "../src/lookup";

test("position", () => {
  expect(position("a")).toBe(0);
  expect(position("b")).toBe(1);
});
