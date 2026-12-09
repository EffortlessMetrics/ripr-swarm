function watchArgs(args) {
  const watch =
    !args.includes('--no-watch')
      ? ['--watch']
      : []
  return [...watch, ...args]
}

module.exports = {watchArgs}
