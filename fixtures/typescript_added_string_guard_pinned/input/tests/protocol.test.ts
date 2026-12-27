import { expect, test } from "vitest";
import { withProtocol } from "../src/protocol";

test("keeps a data URL", () => {
  expect(withProtocol("data:text/plain,hi", "https://")).toBe("data:text/plain,hi");
});
