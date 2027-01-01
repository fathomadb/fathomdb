import test from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { mkdtemp, readdir, readFile, rm, writeFile } from "node:fs/promises";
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
  throw error ?? new Error("workspaces-export-0840 deadline");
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
      launchTmp = await mkdtemp(join(tmpdir(), "i68-installed-is40-"));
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
      await page.goto(pathToFileURL(info.bootstrap).href);
      await page.waitForURL(`http://${info.address}/`);
      await page.getByRole("button", { name: "Attach database", exact: true }).click();
    }
    await page.getByRole("heading", { name: "Database inventory", exact: true }).waitFor();
    return { page, close };
  } catch (err) {
    await close();
    throw err;
  }
}

test(
  "IS-40: in-session history, bookmarking, workspace save/load across live drift, saved-query rerun, and filtered export (JSON/NDJSON/CSV)",
  { timeout: 120000 },
  async () => {
    const dir = await mkdtemp(join(tmpdir(), "inspector-is40-"));
    const outDir = await mkdtemp(join(dir, "out-"));
    const db = boundedExecFileSync(
      `${root}/target/debug/examples/fixture`,
      [dir, "linked"],
      { encoding: "utf8" },
      120000,
    ).trim();

    const { page, close } = await openInspectorPage(db);
    const consoleErrors = [];
    const pageErrors = [];
    const externalRequests = [];
    page.on("console", (msg) => {
      if (msg.type() === "error") consoleErrors.push(msg.text());
    });
    page.on("pageerror", (err) => pageErrors.push(String(err)));
    page.on("request", (req) => {
      const url = req.url();
      if (!url.startsWith("http://127.0.0.1:") && !url.startsWith("data:") && !url.startsWith("file:")) {
        externalRequests.push(url);
      }
    });

    try {
      // 1. Browse Canonical nodes (records query history) & export filtered subset in NDJSON, JSON, CSV.
      await page.getByRole("button", { name: "Canonical nodes", exact: true }).click();
      await page.getByRole("heading", { name: "node records", exact: true }).waitFor();

      const browseNdjson = join(outDir, "browse.ndjson");
      const browseJson = join(outDir, "browse.json");
      const browseCsv = join(outDir, "browse.csv");
      for (const [fmt, dest] of [
        ["ndjson", browseNdjson],
        ["json", browseJson],
        ["csv", browseCsv],
      ]) {
        await page.getByLabel("Export subset destination path", { exact: true }).fill(dest);
        await page.getByLabel("Export subset format", { exact: true }).selectOption(fmt);
        await page.getByLabel("Include body preview (max 4096 B)", { exact: true }).check();
        await page.getByTestId("filtered-export-submit").click();
        await page
          .getByTestId("filtered-export-status")
          .getByText(new RegExp(`Export complete \\(${fmt}\\)`, "i"))
          .waitFor();
      }
      // Verify exported files on disk are valid.
      const ndLines = (await readFile(browseNdjson, "utf8")).trim().split("\n");
      assert.ok(ndLines.length >= 2, "ndjson must contain rows + footer");
      assert.equal(JSON.parse(ndLines.at(-1))._export_footer.status, "complete");
      const parsedJson = JSON.parse(await readFile(browseJson, "utf8"));
      assert.equal(parsedJson.format, "fathomdb-inspector-filtered-export-v1");
      assert.ok(parsedJson.items.length >= 1);
      const csvText = await readFile(browseCsv, "utf8");
      assert.ok(csvText.startsWith("class,scope,write_cursor,"));
      assert.ok(csvText.includes("\r\n"));

      // 2. Bookmark `derived`, verify `Bookmark record` is HIDDEN on attribute detail, then bookmark `alpha`.
      await page.getByRole("button", { name: "Inspect derived", exact: true }).click();
      await page.getByRole("heading", { name: "Record detail", exact: true }).waitFor();
      await page.getByTestId("bookmark-record-btn").click();

      // Open materialized attribute `title` -> Bookmark button must NOT be rendered!
      await page.getByRole("button", { name: "Open materialized attribute title", exact: true }).click();
      await page.getByText("attribute", { exact: true }).waitFor();
      assert.equal(
        await page.getByTestId("bookmark-record-btn").count(),
        0,
        "Bookmark record must be hidden on attribute detail",
      );

      // Navigate back to nodes and bookmark `alpha`.
      await page.getByRole("button", { name: "Canonical nodes", exact: true }).click();
      await page.getByRole("heading", { name: "node records", exact: true }).waitFor();
      await page.getByRole("button", { name: "Inspect alpha", exact: true }).click();
      await page.getByRole("heading", { name: "Record detail", exact: true }).waitFor();
      await page.getByTestId("bookmark-record-btn").click();

      // 3. Run Lexical query & export results via Lexical Export bar (handles mode).
      await page.getByRole("button", { name: "Text retrieval", exact: true }).click();
      await page.getByLabel("Query text", { exact: true }).fill("derived");
      await page.getByRole("button", { name: "Run lexical query", exact: true }).click();
      await page.getByRole("region", { name: "Lexical results", exact: true }).waitFor();
      const lexOut = join(outDir, "lexical-results.json");
      await page.getByLabel("Export subset destination path", { exact: true }).fill(lexOut);
      await page.getByLabel("Export subset format", { exact: true }).selectOption("json");
      await page.getByTestId("filtered-export-submit").click();
      await page
        .getByTestId("filtered-export-status")
        .getByText(/Export complete \(json\)/i)
        .waitFor();
      const lexJson = JSON.parse(await readFile(lexOut, "utf8"));
      assert.ok(lexJson.items.length >= 1, "lexical handles export must contain >= 1 row");

      // 4. Open Workspaces view: verify session history, promote query to Saved Queries, save workspace file.
      await page.getByRole("button", { name: "Workspaces", exact: true }).click();
      await page.getByRole("heading", { name: "Investigation workspaces", exact: true }).waitFor();
      await page.getByTestId("workspace-history-item").first().waitFor();
      // Save the first history item into Saved queries.
      await page.getByTestId("history-save-query-btn").first().click();
      await page.getByTestId("workspace-saved-query-item").first().waitFor();

      // Verify both bookmarks are listed as valid.
      const bmStatusesBefore = await page.getByTestId("bookmark-status").allTextContents();
      assert.deepEqual(bmStatusesBefore, ["valid", "valid"]);

      const wsPath = join(outDir, "investigation-v1.json");
      await page.getByLabel("Workspace save path", { exact: true }).fill(wsPath);
      await page.getByTestId("workspace-save-btn").click();
      await page.getByTestId("workspace-save-status").getByText(/Saved workspace/i).waitFor();

      // 5. Trigger a LIVE coexisting writer transition (`alpha` -> Deleted).
      // Wait for validate()'s 500 ms poll to trigger invalidate() -> bookmarks preserve locators as `needs_revalidate`!
      boundedExecFileSync(
        `${root}/target/debug/examples/fixture`,
        [db, "transition-deleted", "alpha"],
        { encoding: "utf8" },
        30000,
      );
      await until(async () => {
        const statuses = await page.getByTestId("bookmark-status").allTextContents();
        return statuses.length === 2 && statuses.every((s) => s === "needs_revalidate");
      }, 15000);

      // 5b. Click "Re-validate bookmarks" directly from the invalidated state -> resolves to 1 valid + 1 changed!
      await page.getByTestId("workspace-revalidate-btn").click();
      await page
        .getByTestId("workspace-load-status")
        .getByText(/1 valid, 1 changed, 0 withheld\/missing/i)
        .waitFor();
      assert.deepEqual(await page.getByTestId("bookmark-status").allTextContents(), [
        "valid",
        "changed",
      ]);

      // 6. Craft a second workspace file from the saved one adding a missing bookmark cursor AND
      //    a minimal `lexical` saved query (omitting optional `filter` and `view` keys),
      //    then load it via Load workspace file -> verify `valid`, `changed`, AND `withheld_or_missing` badges!
      const savedObj = JSON.parse(await readFile(wsPath, "utf8"));
      savedObj.saved_queries.unshift({
        id: "q-minimal-lexical",
        label: "Minimal lexical query",
        op: "lexical",
        request: {
          op: "lexical",
          route: "body",
          query: "derived",
          property: null,
          limit: 10,
        },
      });
      savedObj.bookmarks.push({
        id: "bm-missing",
        label: "Missing record",
        class: "node",
        write_cursor: "99999999",
        entry_id: null,
        scope: "",
        expected_revision_id: null,
        expected_logical_id: "missing-logical",
        expected_state: "active",
        expected_superseded: false,
      });
      const wsWithMissing = join(outDir, "investigation-with-missing.json");
      await writeFile(wsWithMissing, JSON.stringify(savedObj, null, 2), { mode: 0o600 });

      await page.getByLabel("Workspace file path", { exact: true }).fill(wsWithMissing);
      await page.getByTestId("workspace-load-btn").click();
      await page
        .getByTestId("workspace-load-status")
        .getByText(/1 valid, 1 changed, 1 withheld\/missing/i)
        .waitFor();
      const restoredStatuses = await page.getByTestId("bookmark-status").allTextContents();
      assert.deepEqual(restoredStatuses, ["valid", "changed", "withheld_or_missing"]);
      const driftText = await page.getByTestId("bookmark-changes").textContent();
      assert.match(driftText, /state_changed/);

      // 7. Re-run minimal `lexical` saved query (no `filter`/`view` keys) from Workspaces view!
      await page.getByTestId("saved-query-rerun-btn").first().click();
      await page.getByRole("region", { name: "Lexical results", exact: true }).waitFor();

      // 8. Verify zero browser storage persistence (localStorage / sessionStorage empty).
      const storageCounts = await page.evaluate(() => ({
        local: window.localStorage.length,
        session: window.sessionStorage.length,
      }));
      assert.equal(storageCounts.local, 0, "localStorage must remain empty");
      assert.equal(storageCounts.session, 0, "sessionStorage must remain empty");

      // 9. Verify zero console errors, page errors, and external network requests.
      assert.deepEqual(consoleErrors, [], `console errors: ${consoleErrors.join("; ")}`);
      assert.deepEqual(pageErrors, [], `page errors: ${pageErrors.join("; ")}`);
      assert.deepEqual(externalRequests, [], `external requests: ${externalRequests.join(", ")}`);
    } finally {
      await close();
      await rm(dir, { recursive: true, force: true });
    }
  },
);
