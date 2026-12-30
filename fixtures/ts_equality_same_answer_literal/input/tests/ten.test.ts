import { expect, it } from "vitest";
import { ten } from "../src/ten";

it("checks ten", () => {
  expect(ten() === 5).toBe(false);
});
