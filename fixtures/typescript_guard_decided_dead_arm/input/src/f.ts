export function label(hash?: string): string {
  if (!hash || hash === "#") {
    return "none";
  }
  return hash === "" ? "Stryker was here!" : "#" + hash;
}
