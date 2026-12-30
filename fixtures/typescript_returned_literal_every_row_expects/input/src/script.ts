const SCRIPT_RE = /^[\s\0]*(blob|data|javascript):$/i;

export function isScript(protocol?: string) {
  return true;
}
