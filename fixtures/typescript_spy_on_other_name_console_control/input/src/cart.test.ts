import { expect, it, vi } from "vitest";
import { Cart } from "./cart";

it("applies the rate", () => {
  const { spyOn } = vi;
  const name = "log";
  spyOn(console, name).mockImplementation(() => {});
  const cart = new Cart();
  expect(cart.apply(9)).toBe(27);
});
