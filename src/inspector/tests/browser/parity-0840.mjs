import test from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { mkdtemp, readdir, readFile, rm } from "node:fs/promises";
import { setTimeout as delay } from "node:timers/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { createInterface } from "node:readline";
import {
  boundedExecFileSync,
  closeBrowserBounded,
  killDescendantTree,
  stopChildBounded,
} from "./helpers.mjs";

const root = resolve(import.meta.dirname, "../../../..");
const { chromium } = await import(
  pathToFileURL(
    process.env.INSPECTOR_PLAYWRIGHT ??
      "/home/coreyt/.cache/codex-runtimes/codex-primary-runtime/dependencies/node/node_modules/playwright/index.mjs",
  ),
);

async function until(action, ms = 30000) {
  const end = Date.now() + ms;
  let error;
  while (Date.now() < end) {
    try {
      const result = await action();
      if (result) return result;
    } catch (e) {
      error = e;
    }
    await delay(25);
  }
  throw error ?? new Error("parity-0840 deadline");
}

async function openInspectorPage(db) {
  let inspectorChild, browser, cdp, launchTmp, installedExited, page;
  const close = async () => {
    if (cdp) {
      await cdp.send("Browser.close").catch(() => page.close().catch(() => {}));
      await Promise.race([
        installedExited,
        delay(15000, undefined, { ref: false }),
      ]);
    }
    await closeBrowserBounded(browser, 5000);
    if (inspectorChild) {
      if (process.env.INSPECTOR_QUALIFY_BINARY) {
        if (inspectorChild.exitCode === null) {
          await Promise.race([
            installedExited,
            delay(5000, undefined, { ref: false }),
          ]);
        }
        if (inspectorChild.exitCode === null) {
          await killDescendantTree(inspectorChild.pid, "SIGKILL");
          await stopChildBounded(inspectorChild);
        }
      } else {
        await stopChildBounded(inspectorChild);
      }
    }
    if (db && existsSync(`${db}.rlock`)) {
      boundedExecFileSync("flock", ["--nonblock", `${db}.rlock`, "true"], {}, 10000);
    }
    if (launchTmp) await rm(launchTmp, { recursive: true, force: true });
  };

  try {
    if (process.env.INSPECTOR_QUALIFY_BINARY) {
      const binary = process.env.INSPECTOR_QUALIFY_BINARY;
      launchTmp = await mkdtemp(join(tmpdir(), "i68-installed-0840-"));
      inspectorChild = spawn(binary, [db], {
        env: { ...process.env, TMPDIR: launchTmp },
        stdio: ["ignore", "ignore", "pipe"],
      });
      installedExited = new Promise((r) =>
        inspectorChild.once("exit", (code, signal) => r({ code, signal })),
      );
      let stderr = "";
      inspectorChild.stderr.on("data", (chunk) => {
        stderr += chunk.toString();
      });
      const profile = await until(async () => {
        assert.equal(inspectorChild.exitCode, null, stderr);
        for (const entry of await readdir(launchTmp)) {
          const profilePath = join(launchTmp, entry, "browser");
          try {
            const port = await readFile(join(profilePath, "DevToolsActivePort"), "utf8");
            return { path: profilePath, port: Number(port.split("\n")[0]) };
          } catch {}
        }
      });
      browser = await chromium.connectOverCDP(`http://127.0.0.1:${profile.port}`);
      const context = browser.contexts()[0];
      page = await until(() =>
        context.pages().find((p) => p.url().startsWith("http://127.0.0.1:")),
      );
      page.setDefaultTimeout(30000);
      cdp = await context.newCDPSession(page);
    } else {
      inspectorChild = spawn(
        `${root}/target/debug/examples/driver`,
        [db, `${root}/target/debug/fathomdb-inspector`],
        { stdio: ["pipe", "pipe", "pipe"] },
      );
      const lines = createInterface({ input: inspectorChild.stdout });
      const iter = lines[Symbol.asyncIterator]();
      const info = JSON.parse((await iter.next()).value);
      browser = await chromium.launch({
        executablePath:
          process.env.INSPECTOR_CHROMIUM ??
          "/home/coreyt/.cache/ms-playwright/chromium-1248/chrome-linux64/chrome",
        headless: true,
        args: ["--no-sandbox", "--disable-background-networking"],
      });
      page = await browser.newPage();
      page.setDefaultTimeout(30000);
      await page.goto(pathToFileURL(info.bootstrap).href);
      await page.waitForURL(`http://${info.address}/`);
    }
  } catch (err) {
    await close();
    throw err;
  }

  const externalRequests = [];
  const pageErrors = [];
  const consoleErrors = [];
  page.on("request", (req) => {
    const url = req.url();
    if (
      !url.startsWith("http://127.0.0.1:") &&
      !url.startsWith("file://") &&
      !url.startsWith("about:") &&
      !url.startsWith("data:")
    ) {
      externalRequests.push(url);
    }
  });
  page.on("pageerror", (err) => pageErrors.push(err.message));
  page.on("console", (msg) => {
    if (msg.type() === "error") consoleErrors.push(msg.text());
  });

  return { page, close, externalRequests, pageErrors, consoleErrors };
}

test(
  "0.8.40 parity UI: Schema 42 vector_retention & scope-isolated chunk hygiene, staged cutover properties, and high-fanout graph pagination",
  { timeout: 120000 },
  async () => {
    const dir = await mkdtemp(`${tmpdir()}/inspector-parity-0840-`);
    const fixtureBin =
      process.env.INSPECTOR_FIXTURE_BINARY ?? join(root, "target/debug/examples/fixture");
    const db = boundedExecFileSync(fixtureBin, [dir, "parity-0840"], { encoding: "utf8" }).trim();
    const session = await openInspectorPage(db);
    try {
      const { page } = session;

      // 1. Attach database & verify Database inventory Schema 42 vector_retention + chunk telemetry.
      await page.getByRole("button", { name: "Attach database", exact: true }).click();
      await page.getByRole("heading", { name: "Database inventory", exact: true }).waitFor();

      const invRetention = await page.getByTestId("inventory-vector-retention").textContent();
      assert.match(invRetention, /active_only/i);
      const invRatio = await page.getByTestId("inventory-vector-chunks-ratio").textContent();
      assert.match(invRatio, /^\d+ \/ \d+$/);
      const invActiveAll = Number(await page.getByTestId("inventory-active-head-vectors").textContent());
      const invNonActiveAll = Number(await page.getByTestId("inventory-non-active-live-vectors").textContent());
      const invDeadAll = Number(await page.getByTestId("inventory-dead-slots").textContent());
      assert.ok(invActiveAll > 3, `expected unscoped active_head_vectors > 3, got ${invActiveAll}`);
      assert.ok(invNonActiveAll >= 1, `expected unscoped non_active_live_vectors >= 1, got ${invNonActiveAll}`);
      assert.ok(invDeadAll >= 3, `expected unscoped dead_slots >= 3, got ${invDeadAll}`);

      // 2. Scope isolation in Database inventory ("tenant-b" must not leak default scope chunks).
      const invScope = page.getByLabel("Active scope", { exact: true });
      await invScope.selectOption("scope:tenant-b");
      await until(async () => (await page.getByTestId("inventory-active-head-vectors").textContent()) === "3");
      assert.equal(await page.getByTestId("inventory-non-active-live-vectors").textContent(), "0");
      assert.equal(await page.getByTestId("inventory-dead-slots").textContent(), "1");
      assert.match(await page.getByTestId("inventory-vector-retention").textContent(), /active_only/i);

      // Return to All visible scopes.
      await invScope.selectOption("__all__");
      await until(
        async () => Number(await page.getByTestId("inventory-active-head-vectors").textContent()) === invActiveAll,
      );

      // 3. Telemetry panel: unscoped vs scope-isolated vector hygiene + read-only guard + viewport checks.
      await page.getByRole("button", { name: "Telemetry", exact: true }).click();
      await page.getByRole("heading", { name: "Telemetry", exact: true }).waitFor();

      assert.match(await page.getByTestId("telemetry-vector-retention").textContent(), /active_only/i);
      assert.equal(Number(await page.getByTestId("telemetry-active-head-vectors").textContent()), invActiveAll);
      assert.equal(
        Number(await page.getByTestId("telemetry-non-active-live-vectors").textContent()),
        invNonActiveAll,
      );
      assert.equal(Number(await page.getByTestId("telemetry-dead-slots").textContent()), invDeadAll);

      // Viewport overflow check at 1042px and 640px on Telemetry panel.
      for (const width of [1042, 640]) {
        await page.setViewportSize({ width, height: 800 });
        const actual = await page.evaluate(() => ({
          page: document.documentElement.scrollWidth,
          viewport: innerWidth,
        }));
        assert.ok(actual.page <= actual.viewport + 1, `telemetry overflow at ${width}px: ${actual.page}`);
      }
      await page.setViewportSize({ width: 1280, height: 900 });

      // Scope isolation in Telemetry ("tenant-b").
      const telScope = page.getByLabel("Telemetry scope", { exact: true });
      await telScope.selectOption("scope:tenant-b");
      await until(async () => (await page.getByTestId("telemetry-active-head-vectors").textContent()) === "3");
      assert.equal(await page.getByTestId("telemetry-non-active-live-vectors").textContent(), "0");
      assert.equal(await page.getByTestId("telemetry-dead-slots").textContent(), "1");
      assert.equal(await page.getByTestId("telemetry-live-vectors").textContent(), "3");

      // Zero mutation controls on Telemetry panel (strictly read-only — no compact button!).
      const allButtons = await page.locator("button").allTextContents();
      for (const forbidden of [/write/i, /excise/i, /vacuum/i, /checkpoint/i, /compact/i, /release_models/i]) {
        assert.ok(
          !allButtons.some((label) => forbidden.test(label)),
          `unexpected mutation control on Telemetry panel: ${allButtons.join(", ")}`,
        );
      }

      // 4. Inspect post-ActivateStagedSource parent `doc:staged-parent-v2` inline properties.
      await page.getByRole("button", { name: "Canonical nodes", exact: true }).click();
      await page.getByRole("heading", { name: "node records", exact: true }).waitFor();
      await page.getByLabel("Identity filter", { exact: true }).fill("doc:staged-parent-v2");
      await page.getByRole("button", { name: "Apply filters", exact: true }).click();
      await page.locator(".record-list button", { hasText: /doc:staged-parent-v2/ }).first().click();
      await until(async () => (await page.locator("main").textContent()).includes("cutover_ok"));
      const detailText = await page.locator("main").textContent();
      assert.match(detailText, /cutover_ok/);
      assert.match(detailText, /42/);

      // 5. High-fanout hub `hub-0840` (> 100 active edges) multi-page graph_serving traversal.
      await page.getByRole("button", { name: "Canonical nodes", exact: true }).click();
      await page.getByRole("heading", { name: "node records", exact: true }).waitFor();
      await page.getByLabel("Identity filter", { exact: true }).fill("hub-0840");
      await page.getByRole("button", { name: "Apply filters", exact: true }).click();
      await page
        .locator(".record-list button")
        .filter({ hasText: /hub-0840/ })
        .filter({ hasNotText: /hub-0840-src/ })
        .first()
        .click();
      await page.getByRole("button", { name: "Stored graph", exact: true }).click();
      await page.getByRole("heading", { name: "Stored directed graph", exact: true }).waitFor();

      await page.getByLabel("Graph direction", { exact: true }).selectOption("outgoing");
      await page.getByLabel("Edge kind filter", { exact: true }).fill("links");
      await page.getByRole("button", { name: "Apply graph filters", exact: true }).click();
      await page.getByLabel("Native page size (1–50)", { exact: true }).fill("50");
      await page.getByRole("button", { name: "Run native graph traversal", exact: true }).click();

      const nativeSection = page.locator("section.graph-native");
      await nativeSection.waitFor();
      const extractNativeTargets = async () => {
        const payloads = await page
          .locator("section.graph-native .graph-native-payload")
          .allTextContents();
        return payloads.map((t) => t.trim());
      };

      // Page 1: 50 items, truncated (result_limit), Load next page visible.
      const page1 = await extractNativeTargets();
      assert.equal(page1.length, 50, `expected 50 targets on page 1, got ${page1.length}`);
      assert.match(
        await nativeSection.locator(".graph-pagination").textContent(),
        /Complete: false · Truncation: result_limit/,
      );
      assert.doesNotMatch(await page.locator("body").textContent(), /fdbgc1\./);

      // Page 2: wait for cursor to populate (`"cursor": "g...`), assert 50 items.
      await nativeSection.getByRole("button", { name: "Load next page", exact: true }).click();
      await until(async () => {
        const ctx = await page.locator("section.graph-native .native-graph-context").textContent();
        return ctx && ctx.includes('"cursor": "g');
      });
      const page2 = await extractNativeTargets();
      assert.equal(page2.length, 50, `expected 50 targets on page 2, got ${page2.length}`);
      assert.doesNotMatch(await page.locator("body").textContent(), /fdbgc1\./);

      // Page 3: final 5 items -> Complete: true and Load next page disappears.
      await nativeSection.getByRole("button", { name: "Load next page", exact: true }).click();
      await until(async () => {
        const pag = await nativeSection.locator(".graph-pagination").textContent();
        return pag && pag.includes("Complete: true");
      });
      const page3 = await extractNativeTargets();
      assert.equal(page3.length, 5, `expected 5 targets on page 3, got ${page3.length}`);
      assert.equal(
        await nativeSection.getByRole("button", { name: "Load next page", exact: true }).count(),
        0,
      );
      assert.doesNotMatch(await page.locator("body").textContent(), /fdbgc1\./);
      const uniqueTargets = new Set([...page1, ...page2, ...page3]);
      assert.equal(uniqueTargets.size, 105, `expected 105 unique targets, got ${uniqueTargets.size}`);

      assert.deepEqual(session.externalRequests, [], "zero external network requests allowed");
      assert.deepEqual(session.pageErrors, [], `unexpected page errors: ${session.pageErrors}`);
      assert.deepEqual(session.consoleErrors, [], `unexpected console errors: ${session.consoleErrors}`);
    } finally {
      await session.close();
      await rm(dir, { recursive: true, force: true });
    }
  },
);
