import { expect, it } from "vitest";
import { slugify } from "./m";

it("returns the expected value", () => {
  expect(slugify("Abc")).toBe("abc");
});
