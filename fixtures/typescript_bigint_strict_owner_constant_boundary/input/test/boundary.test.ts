import { pickOwnerConst } from "../src/boundary";

test("number argument at a bigint owner-constant boundary stays inert", () => {
  expect(pickOwnerConst(4)).toBe("b");
});
