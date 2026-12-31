import { expect, it } from "vitest";
import { size } from "./size";

it("names the size", () => {
  for (const n of [12, 20]) {
    expect(size(n)).toBe("big");
  }
});
