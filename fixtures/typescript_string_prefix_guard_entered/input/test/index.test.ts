import { expect, test } from "vitest";
import { withProtocol } from "../src/index";

test("withProtocol", () => {
  expect(withProtocol("data:x", "https://")).toBe("data:x");
});
