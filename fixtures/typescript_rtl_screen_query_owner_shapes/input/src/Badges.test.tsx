import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import { Code, Early, Entity, Helper, Hidden, Join, Named, Nested, Undef } from "./Badges";

afterEach(cleanup);

test("undef caps", () => {
  render(<Undef n={10} />);
  expect(screen.getByText("9+")).toBeInTheDocument();
});

test("early caps", () => {
  render(<Early n={10} />);
  expect(screen.getByText("9+")).toBeInTheDocument();
});

test("code caps", () => {
  render(<Code n="&#49;0" />);
  expect(screen.getByText("9+")).toBeInTheDocument();
});

test("join caps", () => {
  render(<Join n={10} />);
  expect(screen.getByText("9+")).toBeInTheDocument();
});

test("named button", () => {
  render(<Named n={10} />);
  expect(screen.getByRole("button", { name: "Save now" })).toBeInTheDocument();
});

test("hidden button", () => {
  render(<Hidden n={10} />);
  expect(screen.getByRole("button", { name: "Save now" })).toBeInTheDocument();
});

test("helper caps", () => {
  render(<Helper n={7} />);
  expect(screen.getByText("9+")).toBeInTheDocument();
});

test("entity button", () => {
  render(<Entity n={10} />);
  expect(screen.getByRole("button", { name: "Save now" })).toBeInTheDocument();
});

test("nested caps", () => {
  render(<Nested n={10} />);
  expect(screen.getByText("9+")).toBeInTheDocument();
});
