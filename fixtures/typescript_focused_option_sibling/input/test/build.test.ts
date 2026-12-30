import { test, expect } from "vitest";
import { build } from "../src/build";
test("t", () => {
  expect(build("x")).toStrictEqual(["xx"]);
});
test("o", { only: true }, () => {});
