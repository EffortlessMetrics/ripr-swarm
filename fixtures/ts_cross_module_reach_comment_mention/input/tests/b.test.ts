import { describe, expect, test } from "vitest";
import { normalize } from "../src/b";

describe("normalize", () => {
  test("puts a slash in front", () => {
    expect(normalize("ab")).toBe("/ab");
  });
});
