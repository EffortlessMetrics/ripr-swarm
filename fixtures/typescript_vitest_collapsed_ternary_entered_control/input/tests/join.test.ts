import { test, expect } from "vitest";
import { joinProto } from "../src/join";

test("join", () => {
  expect(joinProto("b")).toBe("b");
  expect(joinProto("b", "pre-")).toBe("pre-b");
});
