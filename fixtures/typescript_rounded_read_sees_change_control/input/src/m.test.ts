import { expect, it } from "vitest";
import { tax } from "./m";

it("rounds the tax", () => {
  expect(Math.round(tax(250))).toBe(50);
});
