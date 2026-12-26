import { test, expect } from "vitest";
import { build } from "../src/build";

test("rebound parameter", () => {
  expect(build("x")).toStrictEqual(["z"]);
});
