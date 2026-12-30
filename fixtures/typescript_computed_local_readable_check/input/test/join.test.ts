import { describe, expect, test } from "vitest";
import { side } from "../src/join";

describe("side", () => {
  const rows = [
    { input: ["a"], out: "inside" },
    { input: ["a", "..", ".."], out: "outside" },
  ];
  for (const t of rows) {
    test(t.input.join("/"), () => {
      expect(side(...t.input)).toBe(t.out);
    });
  }
});

test("back at the start", () => {
  expect(side("a", "..")).toBe("outside");
});
