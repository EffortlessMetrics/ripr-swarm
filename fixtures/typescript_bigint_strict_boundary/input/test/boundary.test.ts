import { pickStrictMixed } from "../src/boundary";

test("bigint argument at a strict numeric boundary stays inert", () => {
  expect(pickStrictMixed(4n)).toBe("b");
});
