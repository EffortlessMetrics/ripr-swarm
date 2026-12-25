import { expect, test } from "vitest";
import { withProtocol } from "../src/url";

test("keeps the protocol alone", () => {
  expect(withProtocol("", "https://")).toBe("https://");
});
