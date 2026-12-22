import { enqueue } from "../src/enqueue";

test("queue length", () => {
  expect(enqueue([], 7).length).toMatchSnapshot();
});
