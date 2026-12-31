import { expect, it } from "vitest";
import { canWrite } from "./access";

it("reads the mask", () => {
  expect(canWrite(0)).toBe(false);
  expect(canWrite(7)).toBe(true);
});
