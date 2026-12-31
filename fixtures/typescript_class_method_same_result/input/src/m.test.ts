import { expect, it } from "vitest";
import { Order } from "./m";

it("charges nothing for an empty order", () => {
  const order = new Order(0);
  expect(order.fee()).toBe(0);
});
