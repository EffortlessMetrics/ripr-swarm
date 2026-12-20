import { expect, it } from "vitest";
import { formatName } from "./format";

it("joins first and last name", () => {
  expect(formatName("Ada", "Lovelace")).toBe("Ada Lovelace");
});
