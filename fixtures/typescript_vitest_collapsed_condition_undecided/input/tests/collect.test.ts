import { expect, test } from "vitest";
import { collect } from "../src/collect";

test("collects strings", () => {
  const out: string[] = [];
  collect(["a"], out);
  expect(out).toEqual(["a"]);
});
