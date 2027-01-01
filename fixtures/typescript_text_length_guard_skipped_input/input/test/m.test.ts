import { it, expect } from "vitest";
import { size } from "../src/m";

it("t", () => {
  expect(size("abc")).toBe(3);
});
