import { expect, it } from "vitest";
import { mk } from "../src/m";

it("builds the record", () => {
  expect(mk("bo").name).toBe("bo");
});
