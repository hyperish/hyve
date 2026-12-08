// Lays the hyperish reference app (`../hyperish`) over the project that
// `hyve init notes --template fullstack` made: what scaffold() in bench.mjs
// does after `hyve init` on every cold run. It starts nothing, so it can be
// checked on a generated project by itself:
//
//   node --input-type=module -e 'import { layHyperish } from "./harness/overlay.mjs";
//     layHyperish("<dir>/notes", { apiPort: 4517, pagePort: 4518, hyve: "hyve 0.1.4" })'
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const REFERENCE = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../hyperish");

/** `version` (what `hyve --version` printed) is `min` or later. */
function atLeast(version, min) {
  const m = /^hyve (\d+)\.(\d+)\.(\d+)/.exec(version.trim());
  if (!m) throw new Error(`cannot read a version in \`hyve --version\`: ${JSON.stringify(version)}`);
  const v = m.slice(1).map(Number);
  for (let i = 0; i < 3; i++) if (v[i] !== min[i]) return v[i] > min[i];
  return true;
}

/** Puts `#[cfg(feature = "ui")]` above the one `anchor` in `text`. */
function gate(file, text, anchor) {
  const at = text.indexOf(anchor);
  if (at < 0 || text.includes(anchor, at + 1)) {
    throw new Error(`${file}: expected one ${JSON.stringify(anchor)} to put behind the \`ui\` feature`);
  }
  return `${text.slice(0, at)}#[cfg(feature = "ui")]\n${text.slice(at)}`;
}

/**
 * Lays the reference files over `dir` and points the project at the
 * harness's ports. `hyve` is what the installed `hyve --version` printed.
 * Returns what it changed beyond the copy.
 */
export function layHyperish(dir, { apiPort, pagePort, hyve }) {
  fs.cpSync(REFERENCE, dir, { recursive: true });

  const toml = path.join(dir, "hyve.toml");
  const proxy = fs.readFileSync(toml, "utf8");
  if (!proxy.includes("127.0.0.1:3000")) throw new Error(`${toml}: no api_proxy at 127.0.0.1:3000 to move to ${apiPort}`);
  fs.writeFileSync(toml, proxy.replace("127.0.0.1:3000", `127.0.0.1:${apiPort}`));

  const cargo = path.join(dir, "Cargo.toml");
  const manifest = fs.readFileSync(cargo, "utf8");
  // From hyve 0.1.4 the template puts serge behind a default `ui` feature
  // and builds the server without it (`default-features = false`), so the
  // serge import and the screen are compiled only with `ui`. The overlay
  // itself carries no cfg: the templates of 0.1.2 and of `main` at 485f5888
  // have no `ui` feature, and their lib.rs routes to `Notes` without one.
  const uiFeature = manifest.includes('ui = ["dep:serge"]');
  if (uiFeature) {
    const file = path.join(dir, "src/notes.rs");
    let text = fs.readFileSync(file, "utf8");
    text = gate(file, text, "use serge::prelude::*;");
    text = gate(file, text, "#[component]\npub fn Notes(");
    fs.writeFileSync(file, text);
  }

  // hyve 0.1.3 and later read the page's and the server's ports under
  // `hyve dev` from `[package.metadata.hyve]`. In 0.1.2 (and at 485f5888)
  // the page server takes 8080 or the next free port.
  const ports = atLeast(hyve, [0, 1, 3]);
  if (ports) {
    if (/^\[package\.metadata\.hyve\]/m.test(manifest)) throw new Error(`${cargo}: already has [package.metadata.hyve]`);
    fs.writeFileSync(
      cargo,
      `${manifest}\n# hyve-stack-bench: the harness's page and API ports.\n[package.metadata.hyve]\ndev-port = ${pagePort}\nserver-port = ${apiPort}\n`,
    );
  }
  return { uiFeature, ports };
}
