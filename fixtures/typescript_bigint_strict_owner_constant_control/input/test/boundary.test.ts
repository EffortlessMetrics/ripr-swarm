import { LIMIT, pickOwnerConst } from "../src/boundary";

test("test-body constant bigint witnesses a same-kind owner boundary", () => {
  const INPUT = 4n;
  expect(pickOwnerConst(INPUT)).toBe("a");
});

test("imported bigint constant witnesses a same-kind owner boundary", () => {
  expect(pickOwnerConst(LIMIT)).toBe("a");
});
