import { expect, it } from "vitest";
import { fee } from "./m";

it("adds the base fee", () => {
  const v = 2;
  {
    const v = fee(10);
    expect(v).toBe(13);
  }
});
