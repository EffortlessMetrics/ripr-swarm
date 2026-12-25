import { expect, it } from "vitest";
import { fee } from "./m";

it("is deterministic", () => {
  const first = fee(1);
  const second = fee(1);
  expect(second).toBe(first);
});
