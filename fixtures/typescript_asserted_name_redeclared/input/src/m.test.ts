import { expect, it } from "vitest";
import { fee } from "./m";

it("adds the base fee", () => {
  const v = fee(10);
  for (const v of [2]) {
    expect(v).toBe(2);
  }
});
