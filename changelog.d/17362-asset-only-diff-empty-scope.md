<!-- section: Fixed -->
- `ripr check` on a change that only touches binary assets no language adapter reads (an image, a font) now reports a complete empty scope and exits 0, like the same asset beside a README edit, instead of "the input is not supported" with exit 2. A source file Git printed as binary still refuses (#17362).
