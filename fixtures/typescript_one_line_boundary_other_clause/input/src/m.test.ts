import { expect, it } from "vitest";
import { pick } from "./m";

it("returns the expected value", () => {
  expect(pick(5, false)).toBe(false);
});
