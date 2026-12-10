export async function loadText(slug: string): Promise<string> {
  const response = await fetch(`/api/${slug}`, {
    headers: { accept: "application/json" },
  });
  const body = (await response.json()) as { text?: string };
  return body.text ?? "";
}
