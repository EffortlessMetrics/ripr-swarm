const REGEX = /^[0-9a-f]{4}$/i;

export function validate(id: unknown) {
  return REGEX.test(id as string);
}
