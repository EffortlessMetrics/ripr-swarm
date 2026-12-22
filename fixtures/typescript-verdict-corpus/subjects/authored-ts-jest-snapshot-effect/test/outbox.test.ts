import { Outbox } from "../src/outbox";

test("outbox messages", () => {
  const box = new Outbox();
  expect(box.send(7)).toMatchSnapshot();
});
