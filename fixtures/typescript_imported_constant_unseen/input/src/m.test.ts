import { expect, it } from "vitest";
import { f } from "./m";

it("tells a named header", () => {
  expect(f("x-id")).toBe(true);
});
