// The headless browser: $CHROME, else Playwright's cached headless shell,
// else an installed Chrome.
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

export function chromePath() {
  if (process.env.CHROME) return process.env.CHROME;
  const cache = path.join(os.homedir(), "Library/Caches/ms-playwright");
  const shells = fs.existsSync(cache)
    ? fs.readdirSync(cache).filter((d) => d.startsWith("chromium_headless_shell-")).sort().reverse()
    : [];
  for (const d of shells) {
    for (const sub of ["chrome-headless-shell-mac-arm64", "chrome-headless-shell-mac-x64", "chrome-headless-shell-linux64"]) {
      const p = path.join(cache, d, sub, "chrome-headless-shell");
      if (fs.existsSync(p)) return p;
    }
  }
  for (const p of ["/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", "/usr/bin/google-chrome", "/usr/bin/chromium"]) {
    if (fs.existsSync(p)) return p;
  }
  throw new Error("no Chrome found: set CHROME, or run `npx playwright install chromium-headless-shell`");
}
