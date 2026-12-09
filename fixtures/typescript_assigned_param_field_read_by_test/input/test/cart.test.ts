import { expect, test } from "vitest";
import { addItem } from "../src/cart";

test("adds an item and marks the cart", () => {
  const cart = { items: [], dirty: true };
  expect(addItem(cart, "a")).toBe(1);
  expect(cart.dirty).toBe(false);
});
