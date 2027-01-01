import { fileURLToPath } from 'node:url';
export default {
  resolve: { alias: { '@box': fileURLToPath(new URL('./src/box.ts', import.meta.url)) } },
};
