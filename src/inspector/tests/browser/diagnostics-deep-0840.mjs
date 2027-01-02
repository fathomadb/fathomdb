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
  throw error ?? new Error("diagnostics-deep-0840 deadline");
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
      launchTmp = await mkdtemp(join(tmpdir(), "i68-installed-is30-"));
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
      const inspectorBin =
        process.env.INSPECTOR_BIN ?? `${root}/target/debug/fathomdb-inspector`;
      inspectorChild = spawn(
        `${root}/target/debug/examples/driver`,
        [db, inspectorBin],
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
  "0.8.40 IS-30 diagnostics, distributions, browse predicates, vector stage compare + 2D PCA SVG, and stored FTS history UI",
  { timeout: 120000 },
  async () => {
    const dir = await mkdtemp(`${tmpdir()}/inspector-is30-`);
    const fixtureBin =
      process.env.INSPECTOR_FIXTURE_BINARY ?? join(root, "target/debug/examples/fixture");
    const db = boundedExecFileSync(fixtureBin, [dir, "diagnostics-deep-0840"], {
      encoding: "utf8",
    }).trim();
    const session = await openInspectorPage(db);
    try {
      const { page } = session;

      await page.getByRole("button", { name: "Attach database", exact: true }).click();
      await page.getByRole("heading", { name: "Database inventory", exact: true }).waitFor();

      // 1. Health & Anomalies: unscoped full check, scoped redaction, and bounded resumable DPI.
      await page.getByRole("button", { name: "Health & anomalies", exact: true }).click();
      await page.getByRole("heading", { name: "Health & anomalies", exact: true }).waitFor();
      await until(async () =>
        (await page.getByTestId("integrity-section-physical").textContent()).includes("clean"),
      );
      await page.getByLabel("Full integrity check", { exact: true }).check();
      await page.getByRole("button", { name: "Run integrity check", exact: true }).click();
      await until(async () =>
        (await page.getByTestId("integrity-section-semantic").textContent()).includes("clean"),
      );

      // Scoped redaction
      await page.getByLabel("Health scope", { exact: true }).selectOption("scope:scope-beta");
      await page.getByTestId("health-scoped-redacted").waitFor();
      assert.match(
        await page.getByTestId("health-scoped-redacted").textContent(),
        /whole_database_check_redacted_when_scoped/,
      );

      // Back to All visible scopes -> bounded data-plane integrity with resume + reference_expired clearing Resume button!
      await page.getByLabel("Health scope", { exact: true }).selectOption("__all__");
      await page.getByTestId("integrity-section-physical").waitFor();
      await page.getByLabel("Max work units (1–10000)", { exact: true }).fill("1");
      await page.getByRole("button", { name: "Run data-plane check", exact: true }).click();
      await until(async () =>
        (await page.getByTestId("dpi-summary").textContent()).includes("partial"),
      );
      await page.getByRole("button", { name: "Resume next bounded step", exact: true }).click();
      await until(async () => (await page.getByTestId("dpi-summary").textContent()).includes("checked"));
      // Expire the live integrity cursor via a real scope-switching API call, then click Resume:
      // UI must display reference_expired feedback and remove the stale Resume button!
      await page.getByRole("button", { name: "Resume next bounded step", exact: true }).waitFor();
      await page.evaluate(async () => {
        const hs = await (await fetch("/handshake")).json();
        await fetch("/api", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({
            build: hs.build,
            protocol: hs.protocol,
            launch: hs.launch,
            attachment: hs.attachment,
            request: {
              op: "lexical",
              route: "body",
              query: "scope-beta",
              property: null,
              filter: {},
              view: {},
              scope: "scope-beta",
              limit: 1,
            },
          }),
        });
      });
      await page.getByRole("button", { name: "Resume next bounded step", exact: true }).click();
      await page.getByTestId("dpi-feedback").waitFor();
      assert.match(
        await page.getByTestId("dpi-feedback").textContent(),
        /Snapshot drifted or cursor expired/,
      );
      assert.equal(
        await page.getByRole("button", { name: "Resume next bounded step", exact: true }).count(),
        0,
        "stale Resume button must be cleared on reference_expired",
      );

      // 2. Distributions view (node + edge)
      await page.getByRole("button", { name: "Distributions", exact: true }).click();
      await page
        .getByRole("heading", { name: "Data summaries & property distributions", exact: true })
        .waitFor();
      await page.getByTestId("distributions-summary").waitFor();
      const distSummary = await page.getByTestId("distributions-summary").textContent();
      assert.match(distSummary, /exhaustive/);
      assert.match(distSummary, /projected_filterable_canonical_property_values_only/);
      assert.match(await page.getByTestId("dist-prop-priority").textContent(), /Present 8/);

      await page.getByLabel("Distribution class", { exact: true }).selectOption("edge");
      await page.getByRole("button", { name: "Compute distributions", exact: true }).click();
      await page.getByTestId("dist-prop-weight").waitFor();

      // 3. Browse property-predicate filter (Nodes: priority >= 8)
      await page.getByRole("button", { name: "Canonical nodes", exact: true }).click();
      await page.getByRole("heading", { name: "node records", exact: true }).waitFor();
      await page
        .getByLabel("Property predicates (JSON)", { exact: true })
        .fill('[{"key":"priority","op":"gte","value":8}]');
      await page.getByRole("button", { name: "Apply filters", exact: true }).click();
      await until(async () => {
        const btns = await page.locator(".record-list button").allTextContents();
        return btns.length === 3 && btns.some((t) => t.includes("doc:a1"));
      });
      const filteredBtns = await page.locator(".record-list button").allTextContents();
      assert.ok(filteredBtns.some((t) => t.includes("doc:a1")));
      assert.ok(filteredBtns.some((t) => t.includes("doc:a2")));
      assert.ok(filteredBtns.some((t) => t.includes("doc:versioned")));
      assert.ok(!filteredBtns.some((t) => t.includes("doc:b2")));

      // 4. Vector Stage Compare + 2D PCA inline SVG (zero inline style, clickable point!)
      await page.getByRole("button", { name: /Inspect doc:a1/ }).click();
      await page.getByRole("button", { name: "Stored vectors", exact: true }).waitFor();
      await page.getByRole("button", { name: "Stored vectors", exact: true }).click();
      await page.getByRole("heading", { name: "Vector inspection", exact: true }).waitFor();

      await page.getByRole("button", { name: /Compare binary vs exact vector row/ }).first().click();
      await page.getByTestId("vector-stage-compare-results").waitFor();
      assert.match(await page.getByTestId("vector-stage-overlap").textContent(), /recall/);
      assert.match(
        await page.getByTestId("vector-pca-warning").textContent(),
        /2D linear projection — not exact distance, not stored edges/,
      );
      const pcaSvg = page.getByTestId("vector-pca-svg");
      await pcaSvg.waitFor();
      const circles = pcaSvg.locator("circle.pca-point");
      const circleCount = await circles.count();
      assert.ok(circleCount >= 5, `expected >= 5 PCA points, got ${circleCount}`);
      const inlineStyleCount = await pcaSvg.locator("[style]").count();
      assert.equal(inlineStyleCount, 0, "PCA SVG must use CSP-safe classes with zero inline style");

      // Click a non-seed PCA point to navigate cleanly to Record Detail.
      await pcaSvg.locator("circle.pca-point:not(.pca-point-seed)").first().click();
      await until(async () => (await page.locator("h2").first().textContent()).includes("Record"));

      // 5. Stored FTS History view (`search_index_v2` superseded_only + text filter)
      await page.getByRole("button", { name: "Stored FTS history", exact: true }).click();
      await page.getByRole("heading", { name: "Stored FTS shadow history", exact: true }).waitFor();
      await page.getByLabel("FTS shadow table", { exact: true }).selectOption("search_index_v2");
      await page.getByLabel("Shadow lifecycle filter", { exact: true }).selectOption("superseded_only");
      await page
        .getByLabel("Shadow text filter (first 4096 bytes)", { exact: true })
        .fill("vintage-v1");
      await page.getByRole("button", { name: "Inspect stored FTS", exact: true }).click();
      await until(async () => (await page.getByTestId("stored-fts-item").count()) === 1);
      const shadowText = await page.getByTestId("stored-fts-item").first().textContent();
      assert.match(shadowText, /superseded/);
      assert.match(shadowText, /vintage-v1/);

      assert.deepEqual(session.externalRequests, [], `external requests: ${session.externalRequests}`);
      assert.deepEqual(session.pageErrors, [], `page errors: ${session.pageErrors}`);
      assert.deepEqual(session.consoleErrors, [], `console errors: ${session.consoleErrors}`);
    } finally {
      await session.close();
      await rm(dir, { recursive: true, force: true });
    }
  },
);
