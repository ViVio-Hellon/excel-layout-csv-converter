/*
  画面を押して動かす ── 変換・機側データ集計・設定の保存・取り込み先の
  選択・配布設定・診断を、**人と同じように押して**確かめます。

      node contract/画面を押す.js <ExcelCsvConverter.exe>            ブラウザ版
      node contract/画面を押す.js <ExcelCsvConverter.exe> --window   窓の版(Windows だけ)

  ブラウザ版: exe を `--browser --no-browser`(ブラウザは自分で開きません)で
  起こし、通知の ready に入っている URL を Chromium で開きます。
  窓の版: exe をそのまま起こし、**窓の中の WebView2 へ繋いで**同じところを
  押します(試験のあいだだけ、WebView2 の調べる口を開けます)。
  どちらも、終わったら `--stop` で止めます。

  **実物のブックは使いません。** 変換に入れるのは、この場で組み立てた
  作り物のブック(`tests/golden/books`)です。
*/
const { chromium } = require("playwright");
const { spawn, spawnSync } = require("child_process");
const fs = require("fs");
const os = require("os");
const path = require("path");

const exe = process.argv[2];
const inWindow = process.argv.includes("--window");
const PROBE = 9333;                       // 窓の中を調べる口(試験のときだけ)
if (!exe) { console.error("exe を渡してください"); process.exit(2); }

const root = path.resolve(__dirname, "..");
const work = fs.mkdtempSync(path.join(os.tmpdir(), "xlcsv-screen-"));
//: ツールと同じ置き場所を見ないと、--status も --stop も**別の相手**を見ます
const env = { ...process.env,
  XLCSV_LOCAL_DIR: path.join(work, "local"),
  XLCSV_LAUNCH_DIR: path.join(work, "launch"),
  XLCSV_QUIET: "1" };
if (inWindow) {
  // 管理者で動かすと効きません。そのときは登録簿(HKLM)で指定します(Actions の段を参照)
  env.WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = `--remote-debugging-port=${PROBE}`;
  env.WEBVIEW2_USER_DATA_FOLDER = path.join(work, "webview2");
}
const outDir = path.join(work, "出力");
const books = path.join(root, "tests", "golden", "books");
fs.mkdirSync(outDir, { recursive: true });

function say(step) { console.log(`\n=== ${step} ===`); }

/** 窓の中の画面へ繋ぐ(窓が出るまで少し待ちます) */
async function openWindow() {
  let last = null;
  for (let n = 0; n < 60; n += 1) {
    try {
      const browser = await chromium.connectOverCDP(`http://127.0.0.1:${PROBE}`);
      const page = browser.contexts().flatMap((c) => c.pages())
        .find((p) => p.url().startsWith("http://app.localhost"));
      if (page) { return { browser, page }; }
      await browser.close();
      last = new Error("窓の中に画面がありません");
    } catch (e) { last = e; }
    await new Promise((done) => setTimeout(done, 500));
  }
  const seen = spawnSync("powershell", ["-NoProfile", "-Command",
    "Get-CimInstance Win32_Process -Filter \"Name='msedgewebview2.exe' or Name='ExcelCsvConverter.exe'\""
    + " | ForEach-Object { $_.CommandLine }"], { encoding: "utf8" });
  console.error("窓の中へ繋げません。動いているもの:\n" + seen.stdout);
  throw last;
}

/** どのタブも、押すと中身が出るか */
async function eachTab(page) {
  say("タブを1つずつ押す");
  for (const name of ["convert", "tally", "plate", "flash", "settings"]) {
    await page.click(`#tab-${name}`);
    await page.waitForSelector(`#panel-${name}`, { state: "visible", timeout: 10000 });
    const text = (await page.innerText(`#panel-${name}`)).trim();
    const styled = await page.evaluate(() => document.styleSheets.length);
    if (text.length < 20 || !styled) throw new Error(`${name} の中身が出ていません`);
    console.log(`${name}: ${text.length} 文字`);
    if (process.env.XLCSV_SHOTS) {
      fs.mkdirSync(process.env.XLCSV_SHOTS, { recursive: true });
      await page.screenshot({ path: path.join(process.env.XLCSV_SHOTS,
        `${inWindow ? "window" : "browser"}-${name}.png`) });
    }
  }
}

async function main() {
  say(inWindow ? "起動(窓の版・ランチャー管理下)" : "起動(ブラウザ版・ランチャー管理下)");
  const how = inWindow ? [] : ["--browser", "--no-browser"];
  const tool = spawn(exe, [...how, "--launcher-protocol", "1"],
    { env, stdio: ["ignore", "pipe", "inherit"] });
  let url = "";
  let ready = false;
  tool.stdout.setEncoding("utf8");
  for await (const chunk of tool.stdout) {
    for (const line of chunk.split(/\r?\n/)) {
      if (!line.trim()) continue;
      console.log("通知:", line);
      try {
        const found = JSON.parse(line);
        if (found.event === "ready") { ready = true; url = found.url || ""; }
        if (found.event === "error") { throw new Error(`起動できません: ${line}`); }
      } catch (e) { if (!(e instanceof SyntaxError)) throw e; }
    }
    if (ready) break;
  }
  if (!ready || (!inWindow && !url)) throw new Error("ready が来ません");

  let browser, page;
  if (inWindow) {
    ({ browser, page } = await openWindow());
  } else {
    browser = await chromium.launch();
    page = await browser.newPage();
  }
  const problems = [];
  page.on("pageerror", (e) => problems.push(`画面で例外: ${e.message}`));
  page.on("console", (m) => { if (m.type() === "error") problems.push(`画面の誤り: ${m.text()}`); });
  // 窓は開いたときの画面をそのまま使い、読み直しても出ることも見ます
  if (inWindow) { await page.reload({ waitUntil: "domcontentloaded" }); }
  else { await page.goto(url, { waitUntil: "domcontentloaded" }); }
  console.log("画面:", page.url());
  await page.waitForSelector("#tab-settings", { timeout: 30000 });
  await page.waitForSelector("#gate", { state: "hidden", timeout: 30000 });
  await page.waitForFunction(() => !document.body.classList.contains("booting"),
    null, { timeout: 30000 });
  const desktop = await page.evaluate(() => document.body.classList.contains("desktop"));
  if (desktop !== inWindow) throw new Error(`窓かどうかの見分けが違います: ${desktop}`);

  await eachTab(page);

  say("設定の保存");
  await page.click("#tab-settings");
  await page.fill("#output_dir", outDir);
  await page.fill("#input_dir", books);
  await page.fill("#line", "HVC");
  await page.click("#save");
  await page.waitForFunction(
    () => (document.querySelector("#settings-msg") || {}).textContent?.includes("保存"),
    null, { timeout: 20000 });
  console.log("保存しました:", await page.textContent("#settings-msg"));

  say("取り込み先の選択(入力フォルダを数える)");
  await page.click("#tab-convert");
  await page.check('input[name="source"][value="folder"]');
  await page.click("#scan");
  await page.waitForFunction(
    () => (document.querySelector("#scan-msg") || {}).textContent?.includes("本"),
    null, { timeout: 20000 });
  const counted = await page.textContent("#scan-msg");
  console.log("数えました:", counted);
  if (!/2 本/.test(counted)) throw new Error(`2本のはずです: ${counted}`);

  say("変換(フォルダから)");
  await page.check('input[name="source"][value="folder"]');
  await page.click("#start");
  await page.waitForFunction(
    () => (document.querySelector("#job-msg") || {}).textContent?.includes("読めた"),
    null, { timeout: 120000 });
  const done = await page.textContent("#job-msg");
  console.log("変換:", done);
  if (!/読めた 2\/2 本/.test(done)) throw new Error(`2冊読めるはずです: ${done}`);
  const madeDay = path.join(outDir, "HVC", "集計", "2026.08", "26");
  if (!fs.existsSync(path.join(madeDay, "集計_2026-08-26_HVC.csv"))) {
    throw new Error(`CSVが出ていません: ${madeDay}`);
  }

  say("機側データ集計(確かめるだけ)");
  await page.click("#tab-tally");
  await page.setInputFiles("#tally-picker", [path.join(root, "tests", "golden", "機側のブック", "機側.xlsx")]);
  await page.waitForFunction(
    () => (document.querySelector("#tally-intake-count") || {}).textContent?.startsWith("1 /"),
    null, { timeout: 30000 });
  await page.check("#tally_dry_run");
  await page.click("#tally-start");
  await page.waitForFunction(
    () => (document.querySelector("#job-msg") || {}).textContent?.includes("シートから"),
    null, { timeout: 120000 });
  console.log("集計:", await page.textContent("#job-msg"));

  say("配布設定の書き出し");
  await page.click("#tab-settings");
  await page.click("#dist-export");
  await page.waitForFunction(
    () => (document.querySelector("#dist-msg") || {}).textContent?.includes("書き出しました"),
    null, { timeout: 20000 });
  console.log("配布設定:", await page.textContent("#dist-msg"));

  say("診断");
  await page.click("#diag-toggle");
  await page.waitForFunction(
    () => (document.querySelector("#diag") || {}).textContent?.includes("アプリID"),
    null, { timeout: 20000 });
  const diag = await page.textContent("#diag");
  if (!/ローカル領域/.test(diag)) throw new Error("診断の中身が足りません");
  console.log("診断は出ました");

  // ここから先は止めるので、画面が「繋がらない」と言うのは当たり前です
  const found = [...problems];
  say("状態と停止(連携契約 v1 §5・§6)");
  const asked = spawnSync(exe, ["--status", "--text"], { encoding: "utf8", env });
  console.log("状態:", asked.status, asked.stdout.trim());
  if (asked.status !== 0) throw new Error(`使えるはずです: ${asked.stdout}`);
  const stopped = spawnSync(exe, ["--stop"], { encoding: "utf8", env });
  console.log("停止:", stopped.status, stopped.stdout.trim());
  if (stopped.status !== 0) throw new Error(`止まるはずです: ${stopped.stdout}`);
  await browser.close().catch(() => {});       // 窓の版は、もう閉じています

  if (found.length) {
    console.error("画面の誤り:\n" + found.join("\n"));
    process.exit(1);
  }
  console.log("\n画面の操作は、ぜんぶ通りました。");
}

main().catch((e) => {
  console.error(e);
  spawnSync(exe, ["--stop", "--force"], { env });   // 後片付け(同じ置き場所で)
  process.exit(1);
});
