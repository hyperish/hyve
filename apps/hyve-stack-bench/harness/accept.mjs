// Checks spec.md rules 3–13 against a running app, through its page origin.
//
//   node accept.mjs <page-url> [--limit N]
//
// --limit N: the app was started with NOTES_CREATE_LIMIT=N (default 1000).
// With N <= 40 the guard (rule 6) is checked too: after this script's own
// POSTs it fills the window and expects the next POST to get 429. Run it
// against a freshly started server so no earlier POST counts.
import { chromium } from "playwright-core";
import { chromePath } from "./chrome.mjs";

export async function accept(browser, pageUrl, { limit = 1000 } = {}) {
  const results = [];
  const check = (rule, ok, detail = "") => results.push({ rule, ok: !!ok, detail });
  const at = (p) => new URL(p, pageUrl).href;
  let posts = 0;
  const post = async (body) => {
    posts++;
    const r = await fetch(at("/v1/notes"), {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: typeof body === "string" ? body : JSON.stringify(body),
    });
    return { status: r.status, body: await r.json().catch(() => null), remaining: r.headers.get("ratelimit-remaining") };
  };
  const list = async () => {
    const r = await fetch(at("/v1/notes"));
    return { status: r.status, body: await r.json().catch(() => null) };
  };
  const tag = Date.now().toString(36);

  // API
  const first = await list();
  check(3, first.status === 200 && Array.isArray(first.body?.data), `GET /v1/notes → ${first.status}`);
  const before = first.body?.data?.length ?? 0;
  const made = await post({ title: `api ${tag}` });
  check(4, made.status === 200 && typeof made.body?.data?.id === "string" && made.body.data.title === `api ${tag}`,
    `POST → ${made.status} ${JSON.stringify(made.body)?.slice(0, 120)}`);
  const emoji120 = await post({ title: "😀".repeat(120) });
  check(5, emoji120.status === 200, `120 emoji (code points) → ${emoji120.status}`);
  for (const [what, body] of [["empty", { title: "" }], ["121 chars", { title: "x".repeat(121) }],
    ["121 emoji", { title: "😀".repeat(121) }], ["number", { title: 7 }], ["no title", {}], ["not JSON", "garbage"]]) {
    const r = await post(body);
    check(5, r.status === 400 && r.body?.error?.code === "invalid_request" && typeof r.body?.error?.requestId === "string",
      `${what} → ${r.status} ${r.body?.error?.code}`);
  }
  const afterApi = await list();
  const rows = afterApi.body?.data ?? [];
  check(5, rows.length === before + 2, `rows ${before} → ${rows.length} (2 valid creates)`);
  check(3, rows.at(-2)?.title === `api ${tag}` && rows.at(-1)?.title === "😀".repeat(120), "creation order");
  const info = await fetch(at("/v1/info")).then(async (r) => ({ status: r.status, body: await r.json().catch(() => null) }));
  check(7, info.status === 200 && /^notes api v/.test(info.body?.data?.message ?? ""), `GET /v1/info → ${JSON.stringify(info.body)}`);

  // Page
  const ctx = await browser.newContext();
  const page = await ctx.newPage();
  try {
    await page.goto(pageUrl);
    await page.getByText("Notes", { exact: true }).first().waitFor({ timeout: 15000 });
    check(9, true, "heading Notes");
    await page.getByText(`api ${tag}`, { exact: true }).waitFor({ timeout: 10000 });
    const text = await page.locator("body").innerText();
    // Each title found after the previous one (titles may repeat or nest).
    let at = 0;
    const missing = rows.findIndex((n) => {
      const i = text.indexOf(n.title, at);
      if (i < 0) return true;
      at = i + n.title.length;
      return false;
    });
    check(10, missing < 0, missing < 0 ? `${rows.length} titles shown in order` : `title #${missing + 1} of ${rows.length} (${rows[missing].title.slice(0, 20)}) not shown in order`);
    const field = page.getByPlaceholder("Title");
    check(11, (await field.count()) === 1, "one field with placeholder Title");
    await field.fill(`enter ${tag}`);
    await field.press("Enter");
    posts++;
    await page.getByText(`enter ${tag}`, { exact: true }).waitFor({ timeout: 10000 });
    check(11, true, "Enter creates");
    check(12, (await field.inputValue()) === "", "field emptied after Enter");
    await field.fill(`click ${tag}`);
    await page.getByRole("button", { name: "Add" }).click();
    posts++;
    await page.getByText(`click ${tag}`, { exact: true }).waitFor({ timeout: 10000 });
    check(11, true, "Add button creates");
    check(12, (await field.inputValue()) === "", "field emptied after Add");
    for (const bad of ["", "y".repeat(121)]) {
      await field.fill(bad);
      await page.getByRole("button", { name: "Add" }).click();
      posts++;
      const msg = page.getByText(/title/i).filter({ hasText: /120/ });
      const ok = await msg.first().waitFor({ timeout: 10000 }).then(() => true, () => false);
      check(13, ok, `refusal message for ${bad.length} chars: ${ok ? await msg.first().innerText() : "none"}`);
    }
    const afterPage = (await list()).body?.data ?? [];
    check(13, afterPage.length === rows.length + 2, `rows ${rows.length} → ${afterPage.length} (2 page creates)`);
    await page.reload();
    await page.getByText(`click ${tag}`, { exact: true }).waitFor({ timeout: 10000 }).then(
      () => check(10, true, "page creates still listed after reload"),
      () => check(10, false, "page creates missing after reload"));
  } catch (e) {
    check("page", false, String(e).split("\n")[0]);
  } finally {
    await ctx.close();
  }

  // Guard: the creates that succeeded certainly counted (whether refused
  // POSTs count is left open by the spec). Keep creating until the server
  // refuses; it must refuse by the time `limit` creates succeeded.
  if (limit <= 40) {
    const start = (await list()).body?.data?.length ?? 0;
    let created = start - before;
    let over = null;
    while (created <= limit) {
      const r = await post({ title: `guard ${created}` });
      if (r.status !== 200) {
        over = r;
        break;
      }
      created++;
    }
    const end = (await list()).body?.data?.length ?? 0;
    check(6, over?.status === 429 && over.body?.error?.code === "rate_limited" && created <= limit && end === before + created,
      `${created} creates accepted in the window (limit ${limit}), then ${over?.status ?? "none"} ${over?.body?.error?.code ?? ""}`);
    const get = await list();
    check(6, get.status === 200, `GET after the limit → ${get.status}`);
  }
  return { ok: results.every((r) => r.ok), results };
}

if (import.meta.url === `file://${process.argv[1]}`) {
  const url = process.argv[2];
  const i = process.argv.indexOf("--limit");
  const limit = i > 0 ? Number(process.argv[i + 1]) : 1000;
  const browser = await chromium.launch({ executablePath: chromePath() });
  const { ok, results } = await accept(browser, url, { limit });
  await browser.close();
  for (const r of results) console.log(`${r.ok ? "pass" : "FAIL"}  rule ${r.rule}  ${r.detail}`);
  console.log(ok ? "ACCEPTED" : "REJECTED");
  process.exit(ok ? 0 : 1);
}
