import { expect, test } from "vitest";
import { describeLoad } from "../src/load";

test("describes the request", () => {
  expect(describeLoad("a")).toBe("/api/a application/json");
});
