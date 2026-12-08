function send(url: string, options: { headers: { accept: string } }): string {
  return `${url} ${options.headers.accept}`;
}

export function describeLoad(slug: string): string {
  const request = send(`/api/${slug}`, {
    headers: { accept: "application/json" },
  });
  return request;
}
