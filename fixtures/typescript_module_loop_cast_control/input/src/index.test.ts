import { expect, it } from "vitest";
import * as lib from "./index";

it("accepts the bound everywhere", () => {
  const results: unknown[] = [];
  for (const key of Object.keys(lib)) results.push((lib as any)[key](5));
  expect(results).toEqual([true, true]);
});
