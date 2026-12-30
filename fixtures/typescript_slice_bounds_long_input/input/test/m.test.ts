import { it, expect } from "vitest";
import { head } from "../src/m";

it("t", () => {
  expect(head("abcdefghijkl")).toBe("abcdefghij");
});
