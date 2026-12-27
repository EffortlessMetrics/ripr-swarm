export async function total(n: number): Promise<Response> {
  return new Response("total " + n * 3, { status: 200 });
}
