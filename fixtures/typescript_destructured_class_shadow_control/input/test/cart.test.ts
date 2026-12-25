import { expect, it } from "vitest";
import { Cart } from "../src/cart";

it("lists the items", async () => {
  const { Cart } = await import("../src/cart");
  expect(new Cart().items(2)).toEqual([6]);
});
