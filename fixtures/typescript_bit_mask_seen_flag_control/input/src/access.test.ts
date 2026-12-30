import { expect, it } from "vitest";
import { canWrite } from "./access";

it("reads the mask", () => {
  expect(canWrite(4)).toBe(true);
});
