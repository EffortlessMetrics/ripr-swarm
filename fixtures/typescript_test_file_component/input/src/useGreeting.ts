export function useGreeting(name?: string) {
  if (name) {
    return `Hello ${name}`
  }
  return 'Hello there'
}
