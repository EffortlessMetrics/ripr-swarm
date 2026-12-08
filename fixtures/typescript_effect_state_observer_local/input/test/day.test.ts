import { expect, it } from "vitest";
import { day, log } from "../src/day";
it("day", () => {
  day(0);
  const entries = log;
  expect(entries).toEqual(["b"]);
});
