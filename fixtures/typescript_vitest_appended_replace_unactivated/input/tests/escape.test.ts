import { test, expect } from "vitest";
import { escapeText } from "../src/escape";

test("escapes ampersands", () => {
  expect(escapeText("a&b")).toBe("a&amp;b");
  expect(escapeText("plain")).toBe("plain");
});
