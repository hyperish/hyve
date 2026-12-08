// Prints the brief for one stack with its column filled in:
//   node race/fill.mjs <hyperish|bun> <folder> [<hyperish root>] > prompt.md
// The hyperish root holds docs/, hyve/, orbic/ and serge/ side by side
// (default: three levels above this bench, i.e. next to hyve/).
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const [stack, folder, root] = process.argv.slice(2);
const hyperish = path.resolve(root ?? path.join(path.dirname(fileURLToPath(import.meta.url)), "../../../.."));
const md = fs.readFileSync(path.join(path.dirname(fileURLToPath(import.meta.url)), "brief.md"), "utf8");
const [table, body] = md.split("\n---\n");
const rows = Object.fromEntries(
  table.split("\n").filter((l) => l.startsWith("| ") && !l.startsWith("| |") && !l.startsWith("|---"))
    .map((l) => l.slice(2, -2).split(" | ")).map(([k, h, b]) => [k, stack === "hyperish" ? h : b]),
);
const ports = stack === "hyperish" ? { api: 4617, page: "" } : { api: 4627, page: 4628 };
const fill = (s) => s
  .replaceAll("{api}", ports.api).replaceAll("{page}", ports.page)
  .replaceAll("{folder}", folder)
  .replaceAll("{hyperish}", hyperish)
  .replaceAll("{stack}", rows.stack).replaceAll("{start}", rows.start)
  .replaceAll("{references}", rows.references).replaceAll("{ports}", rows.ports)
  .replaceAll("{dev command}", rows["dev command"].replace(/^`([^`]*)`.*$/, "$1"))
  .replaceAll("{production}", rows.production).replaceAll("{tests}", rows.tests.replace(/`/g, ""));
console.log(fill(fill(body)).trim());
