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
  throw error ?? new Error("parity-0839 deadline");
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
      launchTmp = await mkdtemp(join(tmpdir(), "i68-installed-"));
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

  const callApi = async (request) =>
    page.evaluate(async (req) => {
      const h = await (await fetch("/handshake")).json();
      const res = await fetch("/api", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          build: h.build,
          protocol: h.protocol,
          launch: h.launch,
          attachment: h.attachment,
          request: req,
        }),
      });
      return res.json();
    }, request);

  return { page, callApi, close, externalRequests, pageErrors, consoleErrors };
}

test(
  "0.8.39 parity UI: graph pagination, F3 predicates, D01 cursor expiry, telemetry panel, and lexical predicates",
  { timeout: 120000 },
  async () => {
    const dir = await mkdtemp(`${tmpdir()}/inspector-parity-0839-`);
    const fixtureBin =
      process.env.INSPECTOR_FIXTURE_BINARY ?? join(root, "target/debug/examples/fixture");
    const db = boundedExecFileSync(fixtureBin, [dir, "parity-0839"], { encoding: "utf8" }).trim();
    const session = await openInspectorPage(db);
    try {
      const { page, callApi } = session;

      // 1. Attach database.
      await page.getByRole("button", { name: "Attach database", exact: true }).click();
      await page.getByRole("heading", { name: "Database inventory", exact: true }).waitFor();

      // 2. Telemetry panel: unscoped live gauges, scoped D01 redaction, refresh, zero write controls.
      await page.getByRole("button", { name: "Telemetry", exact: true }).click();
      await page.getByRole("heading", { name: "Telemetry", exact: true }).waitFor();
      const bannerText = await page.locator(".metrics-banner").textContent();
      assert.match(bannerText, /per-engine-handle in-process/i);
      assert.match(bannerText, /redacted when scoped/i);

      const storageCard = page.getByRole("region", { name: "Storage and projection gauges" });
      assert.match(await storageCard.textContent(), /Storage gauges available\s*true/i);
      assert.doesNotMatch(await storageCard.textContent(), /Redacted \(scoped session/);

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

      // Switch telemetry scope to "alpha" -> D01 redaction visible.
      const telemetryScope = page.getByLabel("Telemetry scope", { exact: true });
      await telemetryScope.selectOption("scope:alpha");
      await until(async () =>
        (await storageCard.textContent()).includes("Redacted (scoped session — D01)"),
      );

      // Switch back to default scope and refresh.
      await telemetryScope.selectOption("__default__");
      await until(async () =>
        (await storageCard.textContent()).includes("Storage gauges availabletrue"),
      );
      await page.getByRole("button", { name: "Refresh telemetry", exact: true }).click();
      await page.getByRole("heading", { name: "Telemetry", exact: true }).waitFor();

      // Zero write/mutation buttons on Telemetry panel.
      const allButtons = await page.locator("button").allTextContents();
      for (const forbidden of [/write/i, /excise/i, /vacuum/i, /checkpoint/i, /release_models/i]) {
        assert.ok(
          !allButtons.some((label) => forbidden.test(label)),
          `unexpected mutation control on Telemetry panel: ${allButtons.join(", ")}`,
        );
      }

      // 3. Graph pagination ("Load next page") + F3 edge/target predicates + zero fdbgc1. leak.
      await page.getByRole("button", { name: "Canonical nodes", exact: true }).click();
      await page.getByRole("heading", { name: "node records", exact: true }).waitFor();
      await page.getByLabel("Identity filter", { exact: true }).fill("parity-root");
      await page.getByRole("button", { name: "Apply filters", exact: true }).click();
      await page.locator(".record-list button", { hasText: /parity-root/ }).first().click();
      await page.getByRole("button", { name: "Stored graph", exact: true }).click();
      await page.getByRole("heading", { name: "Stored directed graph", exact: true }).waitFor();

      await page.getByLabel("Graph direction", { exact: true }).selectOption("outgoing");
      await page.getByLabel("Edge kind filter", { exact: true }).fill("links");
      await page.getByRole("button", { name: "Apply graph filters", exact: true }).click();
      await page.getByLabel("Native page size (1–50)", { exact: true }).fill("2");
      await page.getByRole("button", { name: "Run native graph traversal", exact: true }).click();

      const nativeSection = page.locator("section.graph-native");
      await nativeSection.waitFor();
      assert.match(
        await nativeSection.locator(".graph-pagination").textContent(),
        /Complete: false · Truncation: result_limit/,
      );
      assert.ok(
        !(await page.locator("body").textContent()).includes("fdbgc1."),
        "DOM must never contain raw fdbgc1. cursor tokens",
      );

      // Walk page 1 -> page 2 -> page 3 until complete: true and "Load next page" disappears,
      // collecting all 6 targets with zero duplicates/misses and asserting zero fdbgc1. on every page.
      const extractNativeTargets = async () => {
        const payloads = await page
          .locator("section.graph-native .graph-native-payload")
          .allTextContents();
        return payloads.map((text) => {
          const parsed = JSON.parse(text);
          return parsed.title;
        });
      };

      const seenTargets = [];
      const page1Targets = await extractNativeTargets();
      assert.equal(page1Targets.length, 2, `page 1 expected 2 targets, got ${page1Targets}`);
      seenTargets.push(...page1Targets);

      await nativeSection.getByRole("button", { name: "Load next page", exact: true }).click();
      await until(async () => {
        const text = await page.locator("section.graph-native .native-graph-context").textContent();
        return text && text.includes('"cursor": "g');
      });
      assert.ok(
        !(await page.locator("body").textContent()).includes("fdbgc1."),
        "DOM must never contain raw fdbgc1. cursor tokens on page 2",
      );
      const page2Targets = await extractNativeTargets();
      assert.equal(page2Targets.length, 2, `page 2 expected 2 targets, got ${page2Targets}`);
      seenTargets.push(...page2Targets);

      await page.locator("section.graph-native").getByRole("button", { name: "Load next page", exact: true }).click();
      await until(async () =>
        (await page.locator("section.graph-native .graph-pagination").textContent()).includes(
          "Complete: true",
        ),
      );
      assert.ok(
        !(await page.locator("body").textContent()).includes("fdbgc1."),
        "DOM must never contain raw fdbgc1. cursor tokens on page 3",
      );
      const page3Targets = await extractNativeTargets();
      assert.equal(page3Targets.length, 2, `page 3 expected 2 targets, got ${page3Targets}`);
      seenTargets.push(...page3Targets);
      assert.equal(seenTargets.length, 6, "3 pages x 2 targets must total 6 items");
      assert.deepEqual(
        [...new Set(seenTargets)].sort(),
        [
          "parity-target-1",
          "parity-target-2",
          "parity-target-3",
          "parity-target-4",
          "parity-target-5",
          "parity-target-6",
        ],
        "exact 6-target union across pages 1..3 with zero duplicates or misses",
      );
      assert.equal(
        await page.locator("section.graph-native").getByRole("button", { name: "Load next page", exact: true }).count(),
        0,
        "Load next page button must disappear once complete: true",
      );

      // F3 edge_predicates & target_predicates in UI.
      await page
        .getByLabel("Edge predicates (JSON)", { exact: true })
        .fill('[{"key":"priority","op":"gte","value":4},{"key":"tag","op":"in","values":["alpha","gamma"]}]');
      await page
        .getByLabel("Target predicates (JSON)", { exact: true })
        .fill('[{"op":"or","predicates":[{"key":"tier","op":"eq","value":"gold"},{"key":"score","op":"lt","value":0.6}]}]');
      await page.getByLabel("Native page size (1–50)", { exact: true }).fill("50");
      await page.getByRole("button", { name: "Run native graph traversal", exact: true }).click();
      await until(async () => {
        const txt = await page.locator("section.graph-native").textContent();
        return txt.includes("parity-target-1") && txt.includes("parity-target-4") && !txt.includes("parity-target-3");
      });

      // Invalid server-refused F3 predicate (ordering op on bool) must render inline feedback
      // while keeping the existing native graph evidence mounted.
      await page
        .getByLabel("Edge predicates (JSON)", { exact: true })
        .fill('[{"key":"active","op":"gt","value":false}]');
      await page.getByRole("button", { name: "Run native graph traversal", exact: true }).click();
      await until(async () =>
        (await page.locator(".graph-feedback").textContent()).includes("Operation did not complete (invalid_range)"),
      );
      assert.ok(
        (await page.locator("section.graph-native .graph-native-payload").count()) > 0,
        "invalid predicate refusal must keep existing native graph evidence mounted",
      );

      // D01 scope-switch cursor rejection via UI + API.
      await page.getByLabel("Edge predicates (JSON)", { exact: true }).fill("");
      await page.getByLabel("Target predicates (JSON)", { exact: true }).fill("");
      await page.getByLabel("Native page size (1–50)", { exact: true }).fill("2");
      await page.getByRole("button", { name: "Run native graph traversal", exact: true }).click();
      await page.locator("section.graph-native").getByRole("button", { name: "Load next page", exact: true }).waitFor();

      // Switch worker engine scope via /api metrics("beta") to invalidate the active graph cursor.
      const betaMetrics = await callApi({ op: "metrics", scope: "beta" });
      assert.equal(betaMetrics.status, "complete");
      assert.equal(betaMetrics.scope.engine_scope, "beta");
      assert.equal(betaMetrics.scope.storage_gauges_available, false);

      // Clicking "Load next page" must show clear inline expiry feedback without destroying graph view
      // or wiping the previously rendered native evidence payloads.
      await page.locator("section.graph-native").getByRole("button", { name: "Load next page", exact: true }).click();
      await until(async () =>
        (await page.locator(".graph-feedback").textContent()).includes("Graph cursor expired or invalidated"),
      );
      await page.getByRole("heading", { name: "Stored directed graph", exact: true }).waitFor();
      assert.ok(
        (await page.locator("section.graph-native .graph-native-payload").count()) > 0,
        "cursor expiry must preserve existing native graph evidence payloads",
      );
      assert.equal(
        await page.locator("section.graph-native").getByRole("button", { name: "Load next page", exact: true }).count(),
        0,
      );

      // 4. Lexical F3 property_predicates (`body` and `property` routes) and BM25F disabled state.
      await page.getByRole("button", { name: "Text retrieval", exact: true }).click();
      await page.getByRole("heading", { name: "Text retrieval", exact: true }).waitFor();
      await page.getByLabel("Query text", { exact: true }).fill("orchid");
      await page
        .getByLabel("Property predicates (JSON)", { exact: true })
        .fill('[{"key":"tier","op":"eq","value":"gold"},{"key":"rank","op":"gte","value":2}]');
      await page.getByRole("button", { name: "Run lexical query", exact: true }).click();
      const lexicalResults = page.locator("section.lexical-results");
      await lexicalResults.waitFor();
      const bodyHitsText = await lexicalResults.textContent();
      assert.match(bodyHitsText, /parity-target-2/);
      assert.doesNotMatch(bodyHitsText, /parity-target-1/);

      // Switch to property route ("summary") with property_predicates.
      await page.getByLabel("Lexical route", { exact: true }).selectOption("property");
      await page.getByLabel("Property name", { exact: true }).fill("summary");
      await page
        .getByLabel("Property predicates (JSON)", { exact: true })
        .fill('[{"key":"tier","op":"eq","value":"bronze"}]');
      await page.getByRole("button", { name: "Run lexical query", exact: true }).click();
      await until(async () => {
        const txt = await page.locator("section.lexical-results").textContent();
        return txt.includes("parity-target-5") && !txt.includes("parity-target-2");
      });

      // Switch to BM25F -> property predicates input disabled.
      await page.getByLabel("Lexical route", { exact: true }).selectOption("bm25f");
      assert.equal(
        await page.getByLabel("Property predicates (JSON)", { exact: true }).isDisabled(),
        true,
        "Property predicates must be disabled on BM25F route",
      );

      // 5. Model-free mode check on Vector inspection when INSPECTOR_QUALIFY_BINARY is unset.
      if (!process.env.INSPECTOR_QUALIFY_BINARY) {
        await page.getByRole("button", { name: "Vector inspection", exact: true }).click();
        await page.getByRole("heading", { name: "Vector inspection", exact: true }).waitFor();
        const servingForm = page.getByRole("form", { name: "Native cached CPU serving" });
        assert.match(await servingForm.textContent(), /unavailable/);
        assert.equal(
          await page.getByLabel("Serving property predicates (JSON)", { exact: true }).isDisabled(),
          true,
        );
        assert.equal(await page.getByLabel("Use graph arm", { exact: true }).isDisabled(), true);
        assert.equal(
          await page.getByRole("button", { name: "Run native hybrid search", exact: true }).isDisabled(),
          true,
        );
      }

      assert.deepEqual(session.externalRequests, [], "zero external network requests allowed");
      assert.deepEqual(session.pageErrors, [], `unexpected page errors: ${session.pageErrors}`);
      assert.deepEqual(session.consoleErrors, [], `unexpected console errors: ${session.consoleErrors}`);
    } finally {
      await session.close();
      await rm(dir, { recursive: true, force: true });
    }
  },
);

test(
  "0.8.39 parity UI (installed cached-cpu): live serving F3 predicates, timings_ms, and graph_frontier",
  { skip: !process.env.INSPECTOR_QUALIFY_BINARY, timeout: 180000 },
  async () => {
    const dir = await mkdtemp(`${tmpdir()}/inspector-parity-0839-vec-`);
    const fixtureBin =
      process.env.INSPECTOR_FIXTURE_BINARY ?? join(root, "target/debug/examples/fixture");
    const db = boundedExecFileSync(fixtureBin, [dir, "parity-0839-vector"], {
      encoding: "utf8",
    }).trim();
    const session = await openInspectorPage(db);
    try {
      const { page } = session;
      await page.getByRole("button", { name: "Attach database", exact: true }).click();
      await page.getByRole("heading", { name: "Database inventory", exact: true }).waitFor();

      await page.getByRole("button", { name: "Vector inspection", exact: true }).click();
      await page.getByRole("heading", { name: "Vector inspection", exact: true }).waitFor();

      // 1. Serving with F3 property_predicates and use_graph_arm = false.
      await page
        .getByLabel("Semantic query text", { exact: true })
        .fill("orbital telemetry calibration beacon");
      await page
        .getByLabel("Serving property predicates (JSON)", { exact: true })
        .fill('[{"key":"tier","op":"eq","value":"gold"}]');
      assert.equal(await page.getByLabel("Use graph arm", { exact: true }).isChecked(), false);
      await page.getByRole("button", { name: "Run native hybrid search", exact: true }).click();

      const results = page.locator("section.serving-results");
      await results.waitFor();
      const firstText = await results.textContent();
      assert.match(firstText, /vec-anchor-gold/);
      assert.doesNotMatch(firstText, /vec-peer-silver/);
      assert.match(await results.locator(".timings-summary").textContent(), /total_tx_ms/);
      assert.match(
        await results.locator(".graph-frontier-summary").textContent(),
        /not requested \(use_graph_arm: false\)/,
      );

      // 2. Enable use_graph_arm = true and run again -> graph_frontier rendered.
      await page.getByLabel("Serving property predicates (JSON)", { exact: true }).fill("");
      await page.getByLabel("Use graph arm", { exact: true }).check();
      await page.getByRole("button", { name: "Run native hybrid search", exact: true }).click();
      await until(async () =>
        (await page.locator("section.serving-results .graph-frontier-summary").textContent()).includes(
          "seeds_resolved",
        ),
      );
      const frontierText = await page
        .locator("section.serving-results .graph-frontier-summary")
        .textContent();
      assert.match(frontierText, /frontier_nonempty\s*true/i);

      assert.deepEqual(session.externalRequests, [], "zero external network requests allowed");
      assert.deepEqual(session.pageErrors, [], `unexpected page errors: ${session.pageErrors}`);
      assert.deepEqual(session.consoleErrors, [], `unexpected console errors: ${session.consoleErrors}`);
    } finally {
      await session.close();
      await rm(dir, { recursive: true, force: true });
    }
  },
);
