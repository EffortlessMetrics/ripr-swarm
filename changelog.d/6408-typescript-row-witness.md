<!-- section: Internal / CI -->
- Check that when two TypeScript or JavaScript tests make equally exact
  assertions, only the one whose input sits on the changed boundary owns the
  witness evidence, in every test order (#6408).
