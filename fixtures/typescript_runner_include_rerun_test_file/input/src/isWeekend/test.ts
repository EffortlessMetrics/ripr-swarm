import { expect, it } from "vitest";
import { isWeekend } from "./index.ts";

it("treats Sunday as a weekend day", () => {
  expect(isWeekend(0)).toBe(true);
});
