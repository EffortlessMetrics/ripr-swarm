import { expect, it } from "vitest";
import { weight } from "./m";

it("reads the weight", () => {
  expect(weight("12kg")).toBe(12);
});
