import { expect, it } from "vitest";
import { Order } from "./m";

it("charges for each item", () => {
  const order = new Order(4);
  expect(order.fee()).toBe(12);
});
