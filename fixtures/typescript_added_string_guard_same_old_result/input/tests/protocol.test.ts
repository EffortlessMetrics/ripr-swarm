import { expect, test } from "vitest";
import { withProtocol } from "../src/protocol";

test("keeps a data URL without a protocol", () => {
  expect(withProtocol("data:text/plain,hi", "")).toBe("data:text/plain,hi");
});
