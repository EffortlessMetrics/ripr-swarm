import { expect, it } from "vitest";
import * as lib from "./index";

it("exports two functions", () => {
  expect(Object.values(lib).length).toBe(2);
  for (const [name, f] of Object.entries(lib)) expect(typeof f, name).toBe("function");
  for (const f of Object.values(lib)) expect(f(5)).toBeDefined();
});
