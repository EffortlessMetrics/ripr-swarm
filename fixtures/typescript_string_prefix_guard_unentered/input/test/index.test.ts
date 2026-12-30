import { expect, test } from "vitest";
import { withProtocol } from "../src/index";

test("withProtocol", () => {
  expect(withProtocol("http://a.com", "https://")).toBe("https://a.com");
});
