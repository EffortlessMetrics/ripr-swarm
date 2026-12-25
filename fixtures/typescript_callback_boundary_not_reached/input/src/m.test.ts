import { expect, it } from "vitest";
import { f } from "./m";

it("returns the expected value", () => {
  expect(f("a1")).toBe("a1");
});
