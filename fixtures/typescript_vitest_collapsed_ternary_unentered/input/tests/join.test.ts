import { test, expect } from "vitest";
import { joinProto } from "../src/join";

test("join", () => {
  expect(joinProto("//a")).toBe("//a");
  expect(joinProto("b")).toBe("b");
});
