import { readFile } from 'node:fs/promises';
import init from './dist/tcode_web.js';

const wasm = await readFile(new URL('./dist/tcode_web_bg.wasm', import.meta.url));
await init({ module_or_path: wasm });
