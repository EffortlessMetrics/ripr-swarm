import { expect, it } from "vitest";
import { pick } from "./m";

it("is off", () => {
  expect(pick(5, false)).toBe(false);
});
