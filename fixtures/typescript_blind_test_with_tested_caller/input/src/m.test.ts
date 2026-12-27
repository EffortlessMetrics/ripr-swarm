import { expect, it } from "vitest";
import { f } from "./m";

it("doubles nothing", () => {
  expect(f(0)).toBe(0);
});
