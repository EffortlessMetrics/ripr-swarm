import { it, expect } from "vitest";
import { label } from "../src/m";

it("t", () => {
  expect(label(null)).toBe("anon");
});
