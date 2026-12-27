import { test, expect } from "vitest";
import { escapeText } from "../src/escape";

test("leaves plain text alone", () => {
  expect(escapeText("plain")).toBe("plain");
});
