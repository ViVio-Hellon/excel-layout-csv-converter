/*
  client_state.js — 画面の合図(連携契約 v1 §6・§10)

  ランチャーは `--stop` でツールを止めます。**保存していない設定**や
  **走っている変換**があるあいだは止めずに 3 を返させたいので、
  画面の様子をサーバー(Rust 側)へ知らせます。

      page    … この読み込みの名札。閉じた知らせが遅れて着いても、
                別の読み込みを生き返らせない
      dirty   … 保存していない設定があるか(`unsaved()` が決めます)
      closed  … 画面を閉じた・移った(`pagehide`)
      hidden  … 裏にあるか。ブラウザは裏のタブのタイマーを間引く・止めるので、
                サーバーは裏の画面を長く待ちます(12時間)

  **閉じる知らせは `sendBeacon`** で送ります ── `fetch` の keepalive は
  届かないことがあります(見本 all-lines-graph-analysis で分かったこと)。

  心拍(`/api/alive`、`health.js`)とは別です。向こうは「誰も見ていなければ
  終わる」ため、こちらは「いま止めてよいか」のためのものです。
*/

const PATH = "/api/client/state";
const TICK_MS = 10000;
const WATCH_MS = 1000;
const PAGE = Math.random().toString(36).slice(2) + Date.now().toString(36);

/** 保存していない変更があるか。画面側が差し替えます(既定は「無い」) */
let unsaved = () => false;

export function watchUnsaved(check) {
  unsaved = check;
}

let sentDirty = null;

function dirtyNow() {
  try { return !!unsaved(); } catch (e) { return false; }
}

export function report(closed) {
  const dirty = dirtyNow();
  sentDirty = dirty;
  const body = JSON.stringify({
    page: PAGE,
    dirty,
    closed: !!closed,
    hidden: document.visibilityState === "hidden",
  });
  if (closed && navigator.sendBeacon
      && navigator.sendBeacon(PATH, new Blob([body], { type: "application/json" }))) {
    return;
  }
  try {
    fetch(PATH, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body,
      keepalive: true,
    }).catch(() => {});
  } catch (e) { /* 知らせられなくても画面は動きます */ }
}

export function start() {
  report(false);
  window.addEventListener("pageshow", () => report(false));
  window.addEventListener("pagehide", () => report(true));
  document.addEventListener("visibilitychange", () => report(false));
  setInterval(() => report(false), TICK_MS);
  // 未保存になった・保存した、はすぐ知らせます(止めてよいかが変わるので)
  setInterval(() => {
    if (dirtyNow() !== sentDirty) { report(false); }
  }, WATCH_MS);
}
