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
  throw error ?? new Error("retrieval-lifecycle-0840 deadline");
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
      launchTmp = await mkdtemp(join(tmpdir(), "i68-installed-is20-"));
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
  "0.8.40 IS-20 retrieval & staged lifecycle UI: CollapseOptions + comparison overlap, Browse state filter, ActiveOnly vector note, Actuation Receipts, and >210 derived-child pagination",
  { timeout: 120000 },
  async () => {
    const dir = await mkdtemp(`${tmpdir()}/inspector-is20-`);
    const fixtureBin =
      process.env.INSPECTOR_FIXTURE_BINARY ?? join(root, "target/debug/examples/fixture");
    const db = boundedExecFileSync(fixtureBin, [dir, "retrieval-lifecycle-0840"], {
      encoding: "utf8",
    }).trim();
    const session = await openInspectorPage(db);
    try {
      const { page } = session;

      await page.getByRole("button", { name: "Attach database", exact: true }).click();
      await page.getByRole("heading", { name: "Database inventory", exact: true }).waitFor();

      // 1. Lexical CollapseOptions + GroupingDiagnostics + Comparison overlap.
      await page.getByRole("button", { name: "Text retrieval", exact: true }).click();
      await page.getByRole("heading", { name: "Text retrieval", exact: true }).waitFor();

      await page.getByLabel("Query text", { exact: true }).fill("beacon collapse");
      await page.getByLabel("Result limit", { exact: true }).fill("20");
      await page.getByRole("button", { name: "Run lexical query", exact: true }).click();
      await until(async () => (await page.locator(".lexical-hit").count()) === 8);
      await page.getByRole("button", { name: "Pin A", exact: true }).click();
      await page.getByText("A pinned.", { exact: true }).waitFor();

      await page.getByLabel("Collapse by property", { exact: true }).fill("parent_doc");
      await page.getByLabel("Max per group (1–100)", { exact: true }).fill("1");
      await page.getByRole("button", { name: "Run lexical query", exact: true }).click();
      await until(async () => (await page.locator(".lexical-hit").count()) === 3);
      const groupingText = await page.getByTestId("lexical-grouping").textContent();
      assert.match(groupingText, /grouped_v1/);
      assert.match(groupingText, /3 groups \/ 3 rows \(max 1\/group\)/);
      await page.getByRole("button", { name: "Pin B", exact: true }).click();
      await page.getByText("B pinned.", { exact: true }).waitFor();

      await page.getByRole("button", { name: "Compare observations", exact: true }).click();
      await page.getByRole("heading", { name: "Compare observations", exact: true }).waitFor();
      const sideBText = await page.locator(".comparison-side-B").textContent();
      assert.match(sideBText, /Collapse: parent_doc \(max 1\/group\)/);
      assert.match(sideBText, /Grouping: grouped_v1/);
      await page.getByLabel("Comparison membership", { exact: true }).selectOption("intersection");
      await until(async () =>
        (await page.locator(".comparison-count").textContent()).includes("3 typed entries"),
      );
      await page.getByRole("button", { name: "Open B original observation", exact: true }).click();
      await page.getByRole("heading", { name: "Text retrieval", exact: true }).waitFor();
      assert.equal(
        await page.getByLabel("Collapse by property", { exact: true }).inputValue(),
        "parent_doc",
      );

      // 2. Browse lifecycle state filter (`pending` & `active` note).
      await page.getByRole("button", { name: "Canonical nodes", exact: true }).click();
      await page.getByRole("heading", { name: "node records", exact: true }).waitFor();
      await page.getByLabel("Lifecycle state filter", { exact: true }).selectOption("pending");
      await page.getByRole("button", { name: "Apply filters", exact: true }).click();
      await until(async () => {
        const text = await page.locator(".record-list").textContent();
        return text.includes("staged-pending-parent") && !text.includes("state active");
      });
      const pendingListText = await page.locator(".record-list").textContent();
      assert.match(pendingListText, /staged-pending-parent/);
      assert.match(pendingListText, /staged-pending-chunk-1/);
      assert.doesNotMatch(pendingListText, /state active/);

      await page.getByLabel("Lifecycle state filter", { exact: true }).selectOption("active");
      await page.getByRole("button", { name: "Apply filters", exact: true }).click();
      await page.getByTestId("browse-active-state-note").waitFor();

      // 3. Stored vectors ActiveOnly materialization_note on superseded vec-sup-note.
      await page.getByLabel("Lifecycle state filter", { exact: true }).selectOption("");
      await page.getByLabel("Identity filter", { exact: true }).fill("vec-sup-note");
      await page.getByRole("button", { name: "Apply filters", exact: true }).click();
      await until(async () => {
        const count = await page.locator(".record-list button").count();
        const text = await page.locator(".record-list").textContent();
        return count === 2 && text.includes("vec-sup-note");
      });
      // First cursor is the older superseded revision (write_cursor ascending).
      await page.locator(".record-list button").first().click();
      await page.getByRole("heading", { name: "Record detail", exact: true }).waitFor();
      await page.getByRole("button", { name: "Stored vectors", exact: true }).click();
      await page.getByRole("heading", { name: "Vector inspection", exact: true }).waitFor();
      const matNote = await page.getByTestId("vector-materialization-note").textContent();
      assert.match(matNote, /absent_under_active_only_retention_policy/);

      // 4. Actuation receipts: pagination, D-01 redaction badge, exact handle navigation, viewport check.
      await page.getByRole("button", { name: "Actuation receipts", exact: true }).click();
      await page.getByRole("heading", { name: "Actuation receipts", exact: true }).waitFor();
      await page.getByLabel("Receipts page size (1–200)", { exact: true }).fill("2");
      await page.getByRole("button", { name: "Apply receipt filters", exact: true }).click();
      await until(async () => (await page.locator(".receipt-card").count()) === 2);

      // Refused receipt referencing missing revision must display redacted_by_policy.
      const refusedCard = page.locator('.receipt-card[data-operation-id="act:is20-02-refused-mismatch"]');
      assert.match(await refusedCard.textContent(), /redacted_by_policy/);

      // Paginate to page 2 via opaque r<32-hex> cursor.
      await page.getByTestId("receipts-next-page").click();
      await until(async () => (await page.locator(".receipt-card").count()) === 1);
      assert.match(
        await page.locator(".receipt-list").textContent(),
        /act:is20-03-put-canonical/,
      );
      assert.equal(await page.getByTestId("receipts-next-page").count(), 0);

      // Viewport overflow check at 1042px and 640px on Actuation receipts.
      for (const width of [1042, 640]) {
        await page.setViewportSize({ width, height: 800 });
        const actual = await page.evaluate(() => ({
          page: document.documentElement.scrollWidth,
          viewport: innerWidth,
        }));
        assert.ok(actual.page <= actual.viewport + 1, `receipts overflow at ${width}px: ${actual.page}`);
      }
      await page.setViewportSize({ width: 1280, height: 900 });

      // Navigate back to page 1 and open an affected target handle from ActivateStagedSource receipt.
      await page.getByRole("button", { name: "First receipts page", exact: true }).click();
      await until(async () => (await page.locator(".receipt-card").count()) === 2);
      const cutoverCard = page.locator('.receipt-card[data-operation-id="act:is20-01-cutover-v2"]');
      await cutoverCard.locator("button", { hasText: /Open affected target/ }).first().click();
      await page.getByRole("heading", { name: "Record detail", exact: true }).waitFor();

      // 5. >210 derived-child pagination in both Associations (Record detail) and Investigate.
      await page.getByRole("button", { name: "Canonical nodes", exact: true }).click();
      await page.getByRole("heading", { name: "node records", exact: true }).waitFor();
      await page.getByLabel("Identity filter", { exact: true }).fill("doc:fanout-parent");
      await page.getByRole("button", { name: "Apply filters", exact: true }).click();
      await until(async () => {
        const count = await page.locator(".record-list button").count();
        const text = await page.locator(".record-list").textContent();
        return count === 1 && text.includes("doc:fanout-parent");
      });
      await page.locator(".record-list button", { hasText: /doc:fanout-parent/ }).first().click();
      await page.getByRole("heading", { name: "Record detail", exact: true }).waitFor();

      await page.getByTestId("associations-load-more-derived").waitFor();
      const beforeAssocSummary = await page
        .getByTestId("associations-summary-recorded_derived")
        .textContent();
      assert.match(beforeAssocSummary, /visible targets 199 \(partial\)/);
      await page.getByTestId("associations-load-more-derived").click();
      await until(async () =>
        (await page.getByTestId("associations-summary-recorded_derived").textContent()).includes(
          "visible targets 215",
        ),
      );
      assert.equal(await page.getByTestId("associations-load-more-derived").count(), 0);

      // Investigate pagination for both recorded_derived and registered_dependency_to_dependents.
      await page.getByRole("button", { name: "Provenance and history", exact: true }).click();
      await page.getByRole("heading", { name: "Provenance and retained history", exact: true }).waitFor();
      await page.getByTestId("investigate-load-more-derived").waitFor();
      await page.getByTestId("investigate-load-more-derived").click();
      await until(async () => (await page.getByTestId("investigate-load-more-derived").count()) === 0);

      if ((await page.getByTestId("investigate-load-dependents").count()) > 0) {
        await page.getByTestId("investigate-load-dependents").click();
      }
      await page.getByTestId("investigate-load-more-dependents").waitFor();
      await page.getByTestId("investigate-load-more-dependents").click();
      await until(
        async () => (await page.getByTestId("investigate-load-more-dependents").count()) === 0,
      );
      const invText = await page.locator(".investigation-links-list").textContent();
      assert.match(invText, /rev:fanout-chunk-214/);

      assert.deepEqual(session.externalRequests, [], `unexpected external requests: ${session.externalRequests}`);
      assert.deepEqual(session.pageErrors, [], `unexpected page errors: ${session.pageErrors}`);
      assert.deepEqual(session.consoleErrors, [], `unexpected console errors: ${session.consoleErrors}`);
    } finally {
      await session.close();
      await rm(dir, { recursive: true, force: true });
    }
  },
);
