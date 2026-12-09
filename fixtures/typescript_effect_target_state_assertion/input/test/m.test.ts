import { expect, test } from "vitest";
import { log, process } from "../src/m";

test("process logs start", () => {
  process(2);
  expect(log).toEqual(["start"]);
});
