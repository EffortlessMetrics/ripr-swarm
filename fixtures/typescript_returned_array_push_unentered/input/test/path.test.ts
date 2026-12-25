import { test, expect } from "vitest";
import { toPath } from "../src/path";

test("plain segments", () => {
  expect(toPath("a.b")).toStrictEqual(["a", "b"]);
});
