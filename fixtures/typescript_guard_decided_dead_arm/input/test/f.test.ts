import { expect, it } from "vitest";
import { label } from "../src/f";
it("label", () => {
  expect(label("abc")).toBe("#abc");
});
