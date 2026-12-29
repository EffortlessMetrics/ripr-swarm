<!-- section: Fixed -->
- TypeScript preview now checks whether adding or removing an operand such as `+ 0` changes a tested numeric return value. It keeps credit when an assertion can distinguish negative zero from zero, and when the edit drops a literal zero term (#11034).
