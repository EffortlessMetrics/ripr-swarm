import { describe, expect, it } from "vitest";
import { show } from "../src/label";

describe("show", () => {
  it("writes the long form of a large count", () => {
    expect(show(100, true)).toBe("100 units");
  });

  it("writes a small count", () => {
    expect(show(3)).toBe("3u");
  });
});
