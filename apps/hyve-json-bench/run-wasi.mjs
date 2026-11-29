// Run the wasm32-wasip1 release binary with Node's monotonic WASI clock.
import { readFile } from "node:fs/promises";
import { WASI } from "node:wasi";

const wasi = new WASI({ version: "preview1", args: [], env: {} });
const code = await readFile(process.argv[2]);
const { instance } = await WebAssembly.instantiate(code, wasi.getImportObject());
wasi.start(instance);
