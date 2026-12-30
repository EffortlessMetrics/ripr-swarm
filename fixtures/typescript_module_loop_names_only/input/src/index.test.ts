import { expect, it } from "vitest";
import * as lib from "./index";

it("exports functions", () => {
  for (const key of Object.keys(lib)) expect(typeof (lib as any)[key]).toBe("function");
  expect(lib.positive(5)).toBe(true);
});
