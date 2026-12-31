import { expect, it } from "vitest";
import { f } from "./m";

it("scales a number", () => {
  expect(f(4)).toBe(8);
});
