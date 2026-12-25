import { expect, test } from "vitest";
import { withProtocol } from "../src/url";

test("adds the protocol", () => {
  expect(withProtocol("a.com", "https://")).toBe("https://a.com");
});
