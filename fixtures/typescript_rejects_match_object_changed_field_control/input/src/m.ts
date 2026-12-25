export class HttpError extends Error {
  code = "E_BAD";
  constructor(message: string, public status: number) {
    super(message);
  }
}
export async function load(id: number): Promise<number> {
  if (id < 0) {
    throw new HttpError("wrong id " + id, 400);
  }
  return id;
}
