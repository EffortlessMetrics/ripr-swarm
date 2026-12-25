import { render, screen } from "@testing-library/react";
import { expect, it } from "vitest";

import { Badge } from "./Badge";

it("shows the count", () => {
  render(<Badge n={3} />);
  expect(screen.getByText("3")).toBeInTheDocument();
});
