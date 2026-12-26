"""起動確認・生存監視・停止(基盤仕様書 2.3 / 2.8 / 2.9)

- `GET  /`               … 準備中なら起動待機画面、終わっていればアプリ画面
- `GET  /favicon.ico`    … タブのアイコン
- `GET  /api/health`     … 起動確認と多重起動の判定。**トークン不要**
- `POST /api/alive`      … 画面の心拍。**トークン不要**(切れても落とさない)
- `POST /api/shutdown`   … 安全な停止。トークン必須
- `GET  /api/diagnostics`… 調べるときの1枚
"""
from __future__ import annotations

import os
import sys
import time

from converter import app_config, boot_screen, intake, jobs, screen_lock
from converter.logging_utils import get_logger, log_paths

from . import Blueprint, Request, Response, html_response, json_response, refuse
from .. import shell

log = get_logger("app.health")

bp = Blueprint("health")


@bp.get("/")
def index(request: Request) -> Response:
    """準備が終わるまでは起動待機画面を出す。

    基盤仕様書 2.3 は「ブラウザーだけが先に開き、接続エラーや未完成の
    画面が表示されることを防ぐ」ことを求めています。**サーバ自身が
    待機画面を出す**ことで、起動直後でも必ず何かが表示されます。

    骨格は `converter.boot_screen` に1つだけ ── 起動サーバ
    (`boot_server`)が出すものと同じです。2枚持つと、直したほうと
    直していないほうが場面によって出ます。

    画面そのものは**毎回サーバへ取りに来させます**。キャッシュから
    出されると、2枚目のタブが「開いてよいか」を聞かずに表示されます。
    """
    app = request.app
    if not app.ready:
        return html_response(boot_screen.render(
            display_name=app.config["DISPLAY_NAME"],
            version_label=app_config.version_label(),
            app_id=app.config["APP_ID"],
            poll_ms=app_config.job_poll_ms(),
            home_url="/",
            log_dir=log_paths()["folder"]))
    return html_response(shell.render("index.html", app.config))


@bp.get("/favicon.ico")
def favicon(request: Request) -> Response:
    """タブのアイコン。**ブラウザは data: を埋めても取りに来ることがある**ので、
    ここでも同じものを返します(取りに来るたびに404がログへ残らないように)。
    """
    return Response(body=shell.favicon().encode("utf-8"),
                    content_type="image/svg+xml",
                    headers={"Cache-Control": "no-store"})


@bp.get("/api/health")
def health(request: Request) -> Response:
    """**アプリを識別できる形で**答える。

    同じポートを別のアプリが使っていることがあるので、HTTPが返ったこと
    だけでは「起動した」と判断できません。待機画面と多重起動の判定は、
    ここが返す `app_id` を見て決めます。形は `boot_server.BootApp.health`
    と同じです。
    """
    app = request.app
    job = jobs.RUNNER.job
    return json_response({
        "app_id": app.config["APP_ID"],
        "display_name": app.config["DISPLAY_NAME"],
        "version": app.config["VERSION"],
        "port": app.config["PORT"],
        "pid": os.getpid(),
        "ready": app.ready,
        "stage": app.config["STAGE"],
        "stage_key": app.config["STAGE_KEY"],
        "startup_error": app.config["STARTUP_ERROR"],
        "uptime_sec": round(time.time() - app.config["STARTED_AT"], 1),
        "monitor_level": app_config.monitor_level(),
        "screen": screen_lock.LOCK.status(),
        "job": {"running": jobs.RUNNER.running, "state": job.state},
    }, **{"Cache-Control": "no-store"})


@bp.post("/api/alive")
def alive(request: Request) -> Response:
    """画面の心拍(基盤仕様書 2.9)。**返すのは状態だけ。**

    業務データを載せないので、トークンを要求しません ── 要求すると、
    トークンが切れた画面が黙って死んだ扱いになり、開いているのに
    自動終了してしまいます(`converter.idle_exit`)。

    本文(どれも省いてよい。省いた古い画面は1枚ぶんとして数えます):

        tab      … タブの名札(`screen.js` の tabId)。**タブごとに数えます**
        page     … 読み込みごとのページ番号。**閉じたページから遅れて着いた
                   合図**(裏に回った・送りかけの心拍)で生き返らせない、
                   また再読込した新しいページを古い「閉じた」で落とさない
        state    … `"visible"` / `"hidden"`。`hidden` は裏に回った合図で、
                   以後は**心拍が止まっても居るものとみなします**(ブラウザは
                   見えていないタブのタイマーを間引く・止めるため)
        leaving  … タブを閉じた合図(`sendBeacon`。古い画面は `closed`)。
                   最後の1枚なら猶予のあとで終わりますが、そのあいだに
                   心拍が戻れば取り消されます
    """
    app = request.app
    payload = request.json()
    screen_id = request.header(screen_lock.HEADER)
    tab = str(payload.get("tab", "") or "").strip()[:80]
    page = str(payload.get("page", "") or "").strip()[:80]
    if app.idle is not None:
        if payload.get("leaving") or payload.get("closed"):
            app.idle.mark_closed(tab, page=page)
        else:
            app.idle.mark_alive(tab, hidden=payload.get("state") == "hidden",
                                page=page)
    return json_response({"ok": True,
                          "screen_ok": screen_lock.LOCK.beat(screen_id),
                          "ready": app.ready})


def _awake() -> dict:
    """スリープを数えない時計の様子(`converter/awake_clock.py`)。"""
    from converter import awake_clock

    clock = awake_clock.get()
    found = clock.last_resume
    return {"watching": clock.watching, "slept": round(clock.slept, 1),
            "last_resume": found.as_dict() if found else None}


@bp.post("/api/shutdown")
def shutdown(request: Request) -> Response:
    """バックエンドを終わらせる。**出どころと、実行中かを確かめてから。**

    止めてよいのは2つだけです。

        いま使っている画面   `X-Screen-Id` が持ち主のもの
        同じ端末の stop.bat  `runtime/instance.json` の合図を持ってくる

    起動トークンだけでは通しません ── あれは画面のHTMLに入っているので、
    **断られた2枚目のタブも持っています。** それで止められると、
    ちゃんと開いている画面の作業を、居ないはずのタブが落とせてしまいます。
    """
    app = request.app
    payload = request.json()
    by_screen = screen_lock.LOCK.holds(request.header(screen_lock.HEADER))
    key = str(payload.get("stop_key", "")) or request.header("x-stop-key")
    if not by_screen and not (app.config["STOP_KEY"]
                              and key == app.config["STOP_KEY"]):
        log.warning("停止を断りました(出どころを確かめられません)")
        return refuse("停止できません",
                      "この操作の出どころを確かめられません。"
                      "いま使っている画面か、stop.bat から止めてください",
                      status=403)
    if jobs.RUNNER.running and not payload.get("force"):
        job = jobs.RUNNER.job
        return json_response({
            "ok": False, "running": True, "reason": "変換中です",
            "detail": f"{job.done}/{job.total} 本まで進んでいます。"
                      "中止して終了しますか?",
        }, status=409)
    if jobs.RUNNER.running:
        jobs.RUNNER.cancel()
    who = "画面" if by_screen else "stop.bat"
    log.info("停止を受け付けました(%s)", who)
    if app.shutdown_hook is not None:
        app.shutdown_hook(f"{who}から停止を頼まれました")
    return json_response({"ok": True})


@bp.get("/api/gate")
def gate(request: Request) -> Response:
    r"""門番だけ通す口 ── **Rust 移行の途中だけ**のもの

    口を1つずつ Rust へ移していますが、**守り(合言葉・画面の錠・心拍)は
    1か所に置いておきます** ── 2か所に書くと、片方だけ直したときに
    片方が緩みます。Rust 側が答える口は、答える前にここを通します。

        Rust の口 ──▶ /api/gate ──▶ app._check(合言葉・画面・心拍)
                   ◀── 200 なら通ってよい / それ以外はその断りをそのまま返す

    **ここへ届いた時点で守りは通っています**(`app.dispatch` が先に見ます)。
    心拍もそこで打たれるので、Rust が答える口でも画面は生きたままです。
    守りごと Rust へ移す段(第1段の終わり)で、この口は消します。
    """
    del request
    return json_response({"ok": True})


@bp.get("/api/diagnostics")
def diagnostics(request: Request) -> Response:
    """調べるときの1枚(基盤仕様書 2.6)。"""
    text = app_config.describe()
    if request.app.config.get("BRIDGE"):
        # デスクトップ版は**ポートを使いません**。番号を出すと、調べる人が
        # そこを見に行って「誰も居ない」で迷います
        text = "\n".join(
            "待ち受け      : 使いません(デスクトップ版 ── 標準入出力)"
            if line.startswith("待ち受け") else line
            for line in text.splitlines())
    return json_response({
        "ok": True,
        "text": text,
        "python": sys.version.split()[0],
        "executable": sys.executable,
        "pid": os.getpid(),
        "logs": log_paths(),
        "local_root": str(app_config.local_root()),
        "config_error": app_config.load_error(),
        "version_problem": app_config.version_problem(),
        # exe と中身の版の食い違い(デスクトップ版だけ。ふだんは空)
        "version_note": app_config.version_note(),
        "intake": str(intake.folder()),
        "idle": request.app.idle.status() if request.app.idle else {},
        # **スリープから戻ったことも出します** ── 「勝手に終わった」
        # 「繋がらなくなった」を追うとき、眠っていたかどうかが先に要ります
        "awake": _awake(),
    })
