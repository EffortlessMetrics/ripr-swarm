import { expect, test } from "vitest";
import { countBeforeClose } from "../src/scan";

test("counts the commas before the bracket", () => {
  expect(countBeforeClose("a,b,c]")).toBe(2);
});
