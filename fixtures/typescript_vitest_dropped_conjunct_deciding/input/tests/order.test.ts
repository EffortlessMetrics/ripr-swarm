import { test, expect } from "vitest";
import { canShip } from "../src/order";

test("ships only paid stocked orders", () => {
  expect(canShip(true, true)).toBe(true);
  expect(canShip(true, false)).toBe(false);
});
