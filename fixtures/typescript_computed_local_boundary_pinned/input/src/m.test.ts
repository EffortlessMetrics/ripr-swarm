import { expect, it } from "vitest";
import { f } from "./m";

it("returns the expected value", () => {
  expect(f(" abc ")).toBe("short");
});
