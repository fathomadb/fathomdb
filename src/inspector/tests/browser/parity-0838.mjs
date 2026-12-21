import test from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { access, mkdtemp, readdir, readFile, rm } from "node:fs/promises";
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
  throw error ?? new Error("parity-0838 deadline");
}

function startWalWarningWriter(dir) {
  const fixtureBin =
    process.env.INSPECTOR_FIXTURE_BINARY ?? join(root, "target/debug/examples/fixture");
  const child = spawn(fixtureBin, [dir, "parity-0838-wal-warning"], {
    stdio: ["pipe", "pipe", "pipe"],
  });
  let stderr = "";
  child.stderr.on("data", (chunk) => {
    stderr += chunk.toString();
  });
  const lines = createInterface({ input: child.stdout });
  const iter = lines[Symbol.asyncIterator]();
  return {
    child,
    async nextMessage() {
      const next = await iter.next();
      assert.equal(next.done, false, `writer exited unexpectedly: ${stderr}`);
      return JSON.parse(next.value);
    },
    async command(cmd) {
      child.stdin.write(`${cmd}\n`);
      return this.nextMessage();
    },
    async close() {
      if (child.exitCode === null) {
        try {
          child.stdin.write("CLOSE\n");
          child.stdin.end();
        } catch {}
        await Promise.race([
          new Promise((r) => child.once("exit", r)),
          delay(10000, undefined, { ref: false }),
        ]);
      }
      if (child.exitCode === null) {
        await stopChildBounded(child);
      }
    },
  };
}

test(
  "0.8.38 parity UI: live ExternalLitestream >64 MiB WAL warning, live commits, live backup, and fail-closed export",
  { timeout: 120000 },
  async () => {
    const dir = await mkdtemp(`${tmpdir()}/inspector-parity-0838-`);
    const outDir = await mkdtemp(`${tmpdir()}/inspector-parity-out-`);
    const writer = startWalWarningWriter(dir);
    let inspectorChild, browser, cdp, launchTmp, installedExited, db;
    try {
      const ready = await writer.nextMessage();
      assert.equal(ready.status, "ready");
      assert.ok(ready.wal_bytes > 67_108_864, `expected WAL > 64 MiB, got ${ready.wal_bytes}`);
      db = ready.db;

      let page;
      let devApi = null;
      if (process.env.INSPECTOR_QUALIFY_BINARY) {
        const binary = process.env.INSPECTOR_QUALIFY_BINARY;
        launchTmp = await mkdtemp(join(tmpdir(), "i58b-installed-"));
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
        await page.goto(pathToFileURL(info.bootstrap).href);
        await page.waitForURL(`http://${info.address}/`);

        // Verify JSON API catalog telemetry directly as well.
        devApi = async () =>
          page.evaluate(async () => {
            const h = await (await fetch("/handshake")).json();
            const res = await fetch("/api", {
              method: "POST",
              headers: { "Content-Type": "application/json" },
              body: JSON.stringify({
                build: h.build,
                protocol: h.protocol,
                launch: h.launch,
                attachment: h.attachment,
                request: { op: "catalog" },
              }),
            });
            return res.json();
          });
      }

      // 1. Attach concurrently to the live ExternalLitestream DB with > 64 MiB pinned WAL.
      await page.getByRole("button", { name: "Attach database", exact: true }).click();
      await page.getByRole("heading", { name: "Database inventory", exact: true }).waitFor();
      assert.match(await page.locator("#session-status").textContent(), /Attached database/);

      if (devApi) {
        const cat = await devApi();
        assert.equal(cat.status, "complete");
        assert.equal(cat.database.mode, "readonly_engine");
        assert.equal(cat.database.is_readonly, true);
        assert.equal(cat.database.immutable, false);
        assert.equal(cat.database.wal_exists, true);
        assert.ok(cat.database.wal_bytes > 67_108_864);
        assert.equal(cat.database.wal_warning_threshold_bytes, 67_108_864);
        assert.equal(cat.database.wal_growth_warning, true);
        assert.equal("wal_replication_mode" in cat.database, false);
      }

      // 2. Verify dedicated Read-Only Posture & WAL Health section and warning banner in UI.
      const healthSection = page.locator("section.wal-health");
      await healthSection.waitFor();
      const healthText = await healthSection.textContent();
      assert.match(healthText, /Read-only \(coexists with active writer\)/);
      assert.match(healthText, /MiB/);
      assert.match(healthText, /64\.0 MiB/);
      const warningBanner = healthSection.locator(".warning");
      await warningBanner.waitFor();
      assert.match(await warningBanner.textContent(), /WAL|checkpoint|Litestream/i);

      // Viewport overflow check at 1042px and 640px.
      for (const width of [1042, 640]) {
        await page.setViewportSize({ width, height: 800 });
        const actual = await page.evaluate(() => ({
          page: document.documentElement.scrollWidth,
          viewport: innerWidth,
        }));
        assert.ok(actual.page <= actual.viewport + 1, `overflow at ${width}px: ${actual.page}`);
      }

      // 3. Live Backup DB succeeds from the UI while writer is active!
      const backupDest = join(outDir, "ui-live-backup.db");
      await page.getByLabel("Backup destination path", { exact: true }).fill(backupDest);
      await page.getByRole("button", { name: "Backup DB", exact: true }).click();
      const backupStatus = page.getByRole("status", { name: "Backup result" });
      await backupStatus.getByText(/Backup complete/i).waitFor();
      await access(backupDest);
      await access(`${backupDest}.sha256`);

      // 4. Export Archive (v2) fails closed with lock held while writer is active,
      //    leaving zero partial artifacts and keeping Inspector attached!
      const exportDest = join(outDir, "ui-blocked-export");
      await page.getByLabel("Export destination path", { exact: true }).fill(exportDest);
      await page.getByLabel("Export format", { exact: true }).selectOption("dir");
      await page.getByRole("button", { name: "Export Archive (v2)", exact: true }).click();
      const exportStatus = page.getByRole("status", { name: "Export result" });
      await exportStatus.getByText(/Database lock is held by another owner|locked/i).waitFor();
      assert.match(await page.locator("#session-status").textContent(), /Attached database/);
      await assert.rejects(() => access(exportDest));

      // 5. Step writer via stdin/stdout barrier to commit a new row. Wait deterministically
      //    for app.js's 500 ms poller to detect the generation change and render
      //    "Refresh this view", click it, and then browse to observe the live commit!
      const committed = await writer.command("COMMIT_MORE");
      assert.equal(committed.status, "committed");

      const refreshBtn = page.getByRole("button", { name: "Refresh this view", exact: true });
      await refreshBtn.waitFor({ timeout: 10000 });
      await refreshBtn.click();
      await page.getByRole("heading", { name: "Database inventory", exact: true }).waitFor();

      await page.getByRole("button", { name: "Canonical nodes", exact: true }).click();
      await page.getByRole("heading", { name: "node records", exact: true }).waitFor();
      await page.getByLabel("Identity filter", { exact: true }).fill("parity-live-commit");
      await page.getByRole("button", { name: "Apply filters", exact: true }).click();
      await page.getByRole("button", { name: /parity-live-commit/ }).waitFor();

      if (cdp) {
        await cdp.send("Browser.close").catch(() => page.close().catch(() => {}));
        const res = await Promise.race([
          installedExited,
          delay(15000, undefined, { ref: false }).then(() => null),
        ]);
        assert.deepEqual(res, { code: 0, signal: null }, "installed inspector must exit cleanly");
      }
    } finally {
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
      await writer.close();
      if (launchTmp) await rm(launchTmp, { recursive: true, force: true });
      await rm(dir, { recursive: true, force: true });
      await rm(outDir, { recursive: true, force: true });
    }
  },
);
