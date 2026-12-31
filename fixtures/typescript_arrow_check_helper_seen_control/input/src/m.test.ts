import { expect, it } from "vitest";
import { fee } from "./m";

const checkFee = (quantity: number, want: number) => {
  expect(fee(quantity)).toBe(want);
};

it("charges for each item", () => {
  checkFee(0, 0);
  checkFee(4, 12);
});
