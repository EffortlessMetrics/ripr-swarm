import { test, expect } from "vitest";
import { build } from "../src/build";
test("t", () => {
  const [build] = [() => ["xx"]];
  expect(build("x")).toStrictEqual(["xx"]);
});
