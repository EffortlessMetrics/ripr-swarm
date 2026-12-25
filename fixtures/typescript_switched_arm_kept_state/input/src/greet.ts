let seen = false;

export function greet(name: string): string {
  let text = name + ": ";
  if (seen) {
    seen = true;
    text += "hello";
  } else {
    text += "welcome back";
  }
  return text;
}
