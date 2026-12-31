import { expect, it } from "vitest";
import { f } from "./m";

it("scales a number", () => {
  expect(f(0)).toBe(0);
});
