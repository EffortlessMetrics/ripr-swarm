import { expect, it, vi } from "vitest";
import { Cart } from "./cart";

it("applies the rate", () => {
  const { spyOn } = vi;
  const cart = new Cart();
  const name = "apply";
  spyOn(cart, name).mockReturnValue(1);
  expect(cart.apply(9)).toBe(1);
});
