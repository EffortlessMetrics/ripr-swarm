import { expect, it } from "vitest";
import { fee } from "./m";

const checkFee = (quantity: number, want: number) => {
  expect(fee(quantity)).toBe(want);
};

it("charges nothing for an empty order", () => {
  const nothing = 0;
  checkFee(nothing, 0);
});
