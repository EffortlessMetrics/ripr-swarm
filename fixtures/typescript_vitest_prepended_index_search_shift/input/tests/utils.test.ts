import { test, expect } from "vitest";
import { position } from "../src/utils";

test("position", () => {
  expect(position("a")).toBe(1);
  expect(position("b")).toBe(-1);
});
