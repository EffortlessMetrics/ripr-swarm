const { Command } = require('../');

test('name sets the program name', () => {
  const program = new Command();
  program.name('foo');
  expect(program.name()).toBe('foo');
});
