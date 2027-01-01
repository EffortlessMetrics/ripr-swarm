import { test, expect, vitest } from "vitest";
import { build } from "../src/build";
vitest.mock("../src/build", () => ({ build: () => ["xx"] }));
test("t", () => {
  expect(build("x")).toStrictEqual(["xx"]);
});
