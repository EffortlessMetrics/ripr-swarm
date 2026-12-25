<!-- section: Changed -->
- TypeScript: when the only related assertion uses a matcher or a Testing Library query that ripr does not read (`toHaveTextContent`, `getByText`, a custom matcher), the finding says that ripr cannot tell and names the test and the matcher or query. It no longer asks for a stronger assertion that the test may already have (#17571).
