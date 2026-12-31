import { render, screen } from "@testing-library/react";
import { expect, it } from "vitest";

import { Price } from "./Price";

it("shows a price of nothing", () => {
  render(<Price cents={0} />);
  expect(screen.getByTestId("price").textContent).toBe("0.00");
});

it("shows euros", () => {
  render(<Price cents={250} />);
  expect(screen.getByTestId("price").textContent).toBe("0.25");
});
