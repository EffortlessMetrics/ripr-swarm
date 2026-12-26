import { it, expect } from "vitest";
import { slug } from "../src/m";

it("t", () => {
  expect(slug("a-b-c")).toBe("a_b_c");
});
