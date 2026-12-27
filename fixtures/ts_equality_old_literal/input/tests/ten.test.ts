import { expect, it } from "vitest";
import { ten } from "../src/ten";

it("checks ten", () => {
  expect(ten() === 10).toBe(false);
});
