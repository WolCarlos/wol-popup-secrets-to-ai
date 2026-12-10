import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdtemp, readFile, writeFile } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import readline from "node:readline";
import { chromium, firefox } from "playwright";

const binary = process.env.WOL_BINARY || path.resolve(
  `target/debug/wol-popup-secrets-to-ai${process.platform === "win32" ? ".exe" : ""}`,
);

function startRequest(project, extraArgs = []) {
  const child = spawn(binary, [
    "--language", "auto", "request", "--project", project,
    "--reason", "SOLO TEST: valori finti", "--no-open", ...extraArgs,
  ], { stdio: ["ignore", "pipe", "pipe"] });
  let stdout = "";
  let stderr = "";
  child.stdout.on("data", chunk => { stdout += chunk; });
  child.stderr.on("data", chunk => { stderr += chunk; });
  const done = new Promise((resolve, reject) => {
    child.once("error", reject);
    child.once("exit", code => code === 0 ? resolve(stdout) : reject(new Error(`CLI ${code}: ${stderr}`)));
  });
  const url = new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error("No popup URL received")), 15000);
    const lines = readline.createInterface({ input: child.stderr });
    lines.on("line", line => {
      try {
        const metadata = JSON.parse(line);
        if (metadata.url) {
          clearTimeout(timer);
          resolve(metadata.url);
        }
      } catch { /* unrelated diagnostic */ }
    });
    child.once("exit", code => {
      clearTimeout(timer);
      reject(new Error(`Popup exited before URL: ${code} ${stderr}`));
    });
  });
  return { child, done, url };
}

async function runSuite(browserType) {
  const browser = await browserType.launch({ headless: true });
  const children = new Set();
  try {
    const context = await browser.newContext({ locale: "it-IT" });
    const page = await context.newPage();
    const project = await mkdtemp(path.join(os.tmpdir(), "wol-browser-test-"));

    const first = startRequest(project, ["--name", "DEMO_API_KEY", "--multiline-name", "OPTIONAL_CERT"]);
    children.add(first.child);
    await page.goto(await first.url);
    assert.match(await page.locator("body").innerText(), /Salva secret/);
    assert.equal(await page.locator("#OPTIONAL_CERT").evaluate(el => el.tagName), "TEXTAREA");
    const reveal = page.locator(".toggle").first();
    await reveal.click();
    assert.equal(await page.locator("#DEMO_API_KEY").getAttribute("type"), "text");
    await reveal.click();
    assert.equal(await page.locator("#DEMO_API_KEY").getAttribute("type"), "password");
    await page.locator("#DEMO_API_KEY").fill("fake-browser-secret");
    await page.locator("#OPTIONAL_CERT").fill("line1\nline2");
    await page.locator("button[value=save]").click();
    await page.getByRole("heading", { name: "Secret salvati" }).waitFor();
    assert.match(await first.done, /"status": "ready"/);
    children.delete(first.child);
    const stored = await readFile(path.join(project, ".wol-popup-secrets-to-ai", "secrets.json"), "utf8");
    assert.ok(stored.includes("ciphertext"));
    assert.ok(!stored.includes("fake-browser-secret"));

    const envPath = path.join(project, "fake.env");
    await writeFile(envPath, "IMPORTED_TOKEN=fake-imported-secret\n");
    const imported = startRequest(project, ["--name", "IMPORTED_TOKEN"]);
    children.add(imported.child);
    await page.goto(await imported.url);
    await page.locator("#env_path").fill(envPath);
    await page.locator("button[value=import_env]").click();
    await page.getByRole("heading", { name: "Secret salvati" }).waitFor();
    assert.match(await imported.done, /"status": "ready"/);
    children.delete(imported.child);

    const overwritten = startRequest(project, ["--name", "DEMO_API_KEY"]);
    children.add(overwritten.child);
    await page.goto(await overwritten.url);
    await page.locator("#DEMO_API_KEY").fill("fake-replacement");
    await page.locator("button[value=save]").click();
    assert.match(await page.locator("body").innerText(), /Conferma esplicitamente/);
    await page.locator("input[name=overwrite_confirmation]").check();
    await page.locator("button[value=save]").click();
    await page.getByRole("heading", { name: "Secret salvati" }).waitFor();
    assert.match(await overwritten.done, /"status": "ready"/);
    children.delete(overwritten.child);
    await context.close();
  } finally {
    for (const child of children) child.kill("SIGTERM");
    await browser.close();
  }
}

await runSuite(chromium);
await runSuite(firefox);
console.log("Chromium and Firefox browser flows passed");
