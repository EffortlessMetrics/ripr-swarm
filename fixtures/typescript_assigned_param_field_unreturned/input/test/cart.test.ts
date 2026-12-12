import { expect, test } from "vitest";
import { addItem } from "../src/cart";

test("adds an item", () => {
  const cart = { items: [], dirty: false };
  expect(addItem(cart, "a")).toBe(1);
});
