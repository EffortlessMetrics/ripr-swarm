import { filterRemote } from "./filter";
import { loadKinds } from "./store";
export function remoteCount(): number {
  return filterRemote(loadKinds()).length;
}
