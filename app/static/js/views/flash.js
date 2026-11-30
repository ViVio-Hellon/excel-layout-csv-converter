/*
  views/flash.js — ライン速報(専用タブ・全画面で見られます)

  日報管理ツールが**直を保存するたび**に書いている `<ライン>.json` を
  読んで、ラインごとに並べます。**読むだけ**で、書くのは向こうです。

  【何分前かを必ず出す】
  速報は止まっていても同じ顔をしています ── 共有が切れた・そのラインが
  今日は動いていない、のどれでも最後の数字が残ります。数字だけ出すと
  止まった数字を今の数字と読み違えるので、**いつ書かれたか**を必ず
  添え、古いものには印を付けます(古さの境はサーバが決めます)。

  【勝手に読み続けません】
  速報タブを**見ているあいだだけ**何秒かおきに読み直します。ほかの
  タブにいるとき・窓を離れているときは止めます ── 共有を無駄に叩かない
  ためと、ログが流れないためです。

  【全画面】
  事務所のモニターに出すためのものです。器(`#flash-screen`)だけを
  全画面にし、**札を大きくします**(大きさは `components.css` が
  `:fullscreen` で決めます)。全画面のあいだは**時計も出します** ──
  離れて見ているときに、画面が生きているかどうかが分かるように。
*/
import { api } from "../api.js";

const $ = (id) => document.getElementById(id);

/** 読み直す間隔(ミリ秒)。**見ているあいだだけ**動きます */
const EVERY_MS = 20000;

let timer = null;
let watching = false;

function number(value) {
  return (value === null || value === undefined)
    ? "―" : Number(value).toLocaleString("ja-JP");
}

/** 目標との差。**±を付けて、色も変えます**(足りていないのが一目で分かる) */
function paintDiff(host, one) {
  if (one.target === null || one.target === undefined) { return; }
  const diff = Number(one.diff || 0);
  const box = document.createElement("div");
  box.className = "flash__diff " + (diff < 0 ? "bad" : "ok");
  const sign = diff > 0 ? "+" : "";
  box.textContent = `目標 ${number(one.target)} / ${sign}${number(diff)}`;
  host.append(box);
}

function card(one) {
  const box = document.createElement("div");
  box.className = "flash" + (one.stale ? " flash--stale" : "");

  const head = document.createElement("div");
  head.className = "flash__head";
  const name = document.createElement("b");
  name.textContent = one.line;
  const when = document.createElement("span");
  when.className = "flash__when";
  // **止まっているかもしれないものは、そう言います**
  when.textContent = one.stale
    ? `${one.age_text}(止まっているかも)`
    : (one.age_text || "時刻が読めません");
  head.append(name, when);

  const total = document.createElement("div");
  total.className = "flash__total";
  total.textContent = number(one.day_total);
  const unit = document.createElement("span");
  unit.className = "flash__unit";
  unit.textContent = "枚";
  total.append(unit);

  const now = document.createElement("div");
  now.className = "flash__now";
  now.textContent = one.shift
    ? `${one.shift}: ${number(one.shift_count)} 枚`
    : "直が分かりません";

  const day = document.createElement("div");
  day.className = "flash__day";
  day.textContent = one.date_label || one.date || "";

  box.append(head, total, now);
  paintDiff(box, one);

  // その日の直ごと(1直 140 ／ 2直 120 …)
  const names = Object.keys(one.shifts || {}).sort();
  if (names.length) {
    const list = document.createElement("div");
    list.className = "flash__shifts";
    list.textContent = names
      .map((key) => `${key} ${number(one.shifts[key])}`).join("　");
    box.append(list);
  }
  box.append(day);
  return box;
}

function paint(data) {
  const host = $("flash-lines");
  host.replaceChildren();
  const problem = $("flash-problem");
  problem.hidden = !data.problem;
  problem.textContent = data.problem || "";
  $("flash-dir").textContent = data.dir || "(未設定)";
  if (data.stale_minutes) { $("flash-stale").textContent = data.stale_minutes; }
  (data.lines || []).forEach((one) => host.append(card(one)));
  tick();
  const at = new Date();
  $("flash-at").textContent = (data.lines || []).length
    ? `読み直し: ${String(at.getHours()).padStart(2, "0")}:`
      + `${String(at.getMinutes()).padStart(2, "0")}`
    : "";
}

/** 全画面のあいだの時計(**画面が生きていることが離れても分かる**)。 */
function tick() {
  const box = $("flash-clock");
  if (!box) { return; }
  const now = new Date();
  box.textContent = full()
    ? `${String(now.getHours()).padStart(2, "0")}:`
      + `${String(now.getMinutes()).padStart(2, "0")}`
    : "";
}

function full() {
  return document.fullscreenElement === $("flash-screen")
    || document.body.classList.contains("flash-big");
}

/** 大きく出す・戻す。
 *
 * まず本物の全画面(Fullscreen API)にします。**断られた窓では窓いっぱい**
 * に広げます ── デスクトップ版の窓(WebView)が全画面を許さないことが
 * あるので、そこで「押しても何も起きない」にしないためです。
 * どちらでも**器の中の「戻る」で戻れます**(全画面は Esc でも)。
 */
function toggleFull() {
  const box = $("flash-screen");
  if (document.fullscreenElement === box) { document.exitFullscreen(); return; }
  if (document.body.classList.contains("flash-big")) { return big(false); }
  if (!box.requestFullscreen) { return big(true); }
  box.requestFullscreen().then(() => { tick(); load(); })
     .catch(() => big(true));
}

/** 窓いっぱい(全画面が使えない窓の逃げ道)。 */
function big(on) {
  document.body.classList.toggle("flash-big", on);
  tick();
  if (on) { load(); }
}

export function load() {
  return api("/api/flash").then((result) => {
    paint(result.data || {});
  }).catch(() => { /* 速報が読めなくても板集計は使えます */ });
}

/** 見ているあいだだけ読み直す(タブを離れたら止める)。 */
function follow(on) {
  if (on === watching) { return; }
  watching = on;
  if (timer) { clearInterval(timer); timer = null; }
  if (!on) { return; }
  load();
  timer = setInterval(() => {
    if (document.hidden) { return; }   // 窓を離れているあいだは読まない
    load();
  }, EVERY_MS);
}

export function wire() {
  $("flash-reload").addEventListener("click", () => load());
  $("flash-full").addEventListener("click", toggleFull);
  $("flash-exit").addEventListener("click", toggleFull);
  // 窓いっぱいのときも Esc で戻れるように(全画面は窓が面倒を見ます)
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && document.body.classList.contains("flash-big")) {
      big(false);
    }
  });
  document.addEventListener("fullscreenchange", () => {
    document.body.classList.toggle("flash-full", full());
    tick();
  });
  setInterval(tick, 10000);
  window.addEventListener("xlcsv:tab", (event) => {
    follow(event.detail === "flash");
  });
  // 窓へ戻ってきたら、待たずに1回読みます(古い数字を見せ続けない)
  document.addEventListener("visibilitychange", () => {
    if (!document.hidden && watching) { load(); }
  });
  return Promise.resolve();
}
