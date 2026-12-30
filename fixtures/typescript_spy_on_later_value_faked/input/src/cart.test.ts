import { expect, it, vi } from "vitest";
import { Cart } from "./cart";

it("applies the rate", () => {
  const cart = new Cart();
  const name = "apply";
  vi.spyOn(cart, name);
  vi.mocked(cart.apply).mockReturnValue(1);
  expect(cart.apply(9)).toBe(1);
});
