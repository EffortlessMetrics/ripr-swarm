import { test, expect } from "vitest";
import { build } from "../src/build";
test("t", function* () {
  expect(build("x")).toStrictEqual(["xx"]);
});
