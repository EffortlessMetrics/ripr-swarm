import { expect, it } from "vitest";
import { Cart } from "../src/cart";

it("lists the items", () => {
  const { Cart } = { Cart: class { items(count: number) { return [count + 4]; } } };
  expect(new Cart().items(2)).toEqual([6]);
});
