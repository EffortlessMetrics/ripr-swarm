import { expect, it } from "vitest";
import { size } from "./size";

it("names the size", () => {
  for (const n of [10, 11]) {
    expect(size(n)).toBe("small");
  }
});
