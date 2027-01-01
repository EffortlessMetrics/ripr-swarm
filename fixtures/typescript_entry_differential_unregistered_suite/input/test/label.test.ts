import { describe, expect, it } from "vitest";
import { show } from "../src/label";

describe("show", () => {
  if (!process.env.LABEL_SLOW) return;

  it("writes a hundred", () => {
    expect(show(100)).toBe("1H");
  });
});
