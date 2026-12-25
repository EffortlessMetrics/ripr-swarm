import { expect, it } from "vitest";
import { f } from "./m";

it("tells a named header", () => {
  expect(f("id-x-")).toBe(false);
});
