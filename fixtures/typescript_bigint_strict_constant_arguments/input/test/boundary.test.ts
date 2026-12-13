import { BIGINT_INPUT, pickStrictMixed } from "../src/boundary";

test("test-body constant bigint at a strict numeric boundary stays inert", () => {
  const INPUT = 4n;
  expect(pickStrictMixed(INPUT)).toBe("b");
});

test("imported constant bigint at a strict numeric boundary stays inert", () => {
  expect(pickStrictMixed(BIGINT_INPUT)).toBe("b");
});
