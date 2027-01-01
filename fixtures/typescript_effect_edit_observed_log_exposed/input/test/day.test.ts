import { expect, test } from "vitest";
import { day, log } from "../src/day";

test("day logs", () => {
  day(0);
  expect(log).toEqual(["b"]);
});
