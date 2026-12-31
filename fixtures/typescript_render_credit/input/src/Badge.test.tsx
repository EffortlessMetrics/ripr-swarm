import { render, screen } from "@testing-library/react";
import { expect, it } from "vitest";

import { Badge } from "./Badge";

it("shows the count", () => {
  render(<Badge n={12} />);
  expect(screen.getByText("10+")).toBeInTheDocument();
});
