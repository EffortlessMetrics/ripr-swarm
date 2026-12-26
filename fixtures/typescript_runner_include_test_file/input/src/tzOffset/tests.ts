import { expect, it } from "vitest";
import { tzOffset } from "./index";

it("returns 0 for an unknown offset", () => {
  expect(tzOffset(undefined)).toBe(0);
});
