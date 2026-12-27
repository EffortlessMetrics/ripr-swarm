import { it, expect } from "vitest";
import { fmt } from "../src/m.js";

it("t", () => {
  expect(fmt(1)).toBe("#1");
});