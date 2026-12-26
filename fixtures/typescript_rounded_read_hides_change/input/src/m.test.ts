import { expect, it } from "vitest";
import { tax } from "./m";

it("rounds the tax", () => {
  expect(Math.round(tax(10))).toBe(2);
});
