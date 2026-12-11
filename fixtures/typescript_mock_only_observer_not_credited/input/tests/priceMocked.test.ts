import { expect, test, vi } from "vitest";
import { price } from "../src/price";

vi.mock("../src/fee", () => ({ fee: () => 5 }));

test("price with a mocked fee", () => {
  expect(price(150)).toBe(5);
});
