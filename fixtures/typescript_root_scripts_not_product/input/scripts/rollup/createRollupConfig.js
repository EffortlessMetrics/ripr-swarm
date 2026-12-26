export function createRollupConfig(options) {
  const extName = options.format === "esm" ? "mjs" : "cjs";
  return { output: { file: `dist/${options.name}.${options.format}.${extName}` } };
}
