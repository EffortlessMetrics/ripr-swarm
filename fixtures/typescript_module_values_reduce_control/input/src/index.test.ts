import { expect, it } from "vitest";
import * as lib from "./index";

it("accepts five everywhere", () => {
  const accepted = Object.values(lib).reduce((count, f) => count + Number(f(5)), 0);
  expect(accepted).toBe(2);
});
