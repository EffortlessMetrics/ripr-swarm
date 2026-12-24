import { describe, test, expect } from "vitest";
import { isRelative } from "../src/utils";

describe("isRelative", () => {
  const tests = [
    { input: "/", out: false },
    { input: ".//", out: true },
    { input: "../test", out: true },
    { input: "https://", out: false },
  ];

  for (const t of tests) {
    test(t.input, () => {
      expect(isRelative(t.input)).toBe(t.out);
    });
  }
});
