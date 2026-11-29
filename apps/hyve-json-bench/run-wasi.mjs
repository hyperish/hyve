// Run the wasm32-wasip1 release binary with Node's monotonic WASI clock.
import { readFile } from "node:fs/promises";
import { WASI } from "node:wasi";

const wasi = new WASI({ version: "preview1", args: process.argv.slice(2), env: {}, returnOnExit: true });
const code = await readFile(process.argv[2]);
const { instance } = await WebAssembly.instantiate(code, wasi.getImportObject());
process.exitCode = wasi.start(instance);
