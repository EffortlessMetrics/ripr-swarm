const {watchArgs} = require('../scripts/test')

test('does not watch with --updateSnapshot', () => {
  expect(watchArgs(['--updateSnapshot'])).toEqual(['--updateSnapshot'])
})
