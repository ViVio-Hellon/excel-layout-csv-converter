# Rust移行 ── 調査（いまあるものの棚卸し）

**この文書は実装前の調査結果です。** 手順の1〜2（現在のコードと依存関係の調査／
機能一覧と依存関係の整理）にあたります。設計は `docs/Rust移行_設計.md`。

---

## 0. 方針書との食い違い（先に3つ）

方針書は「Python + Flask で構築されているシステム」から始まっていますが、
このリポジトリを調べた結果、**前提が3つ違います**。移行設計はこの3つを
踏まえたものにしてあります。

| 方針書 | 実際 | 影響 |
|---|---|---|
| Flask を使っている | **使っていません。** 待ち受けは標準ライブラリの `http.server` 自前実装（`app/__init__.py` 198行）。`requirements.txt` は**空**（追加パッケージ0個） | 「Flask → Axum」は**置き換えではなく、自前の小さな待ち受けを Axum に寄せる**話。難しさは下がります |
| Python の処理を Rust に置き換える | 置き換える量のうち**半分以上（11,723行）が `vendor/`** ＝ **他リポジトリ（日報管理ツール）の写し**。写しは「CSVを1バイトも違わないものにする」ために置いてあり、このリポジトリでは直さない約束（`VENDOR.md`） | ここが移行の山であり、**唯一の経営判断**（後述 §4） |
| 窓は Python から起動 | **外枠はすでに Rust**（`src-tauri/`、1,221行）。Python は Tauri の子プロセスで、標準入出力でやりとり（ポートを開かない） | 「Rust製EXEからブラウザ画面を起動」は**すでに半分できています** |

---

## 1. 全体の大きさ

| ところ | 中身 | 行数 | 移行での扱い |
|---|---|---|---|
| `vendor/` | 日報管理ツールの写し（48本） | **12,837**（うち到達するのは45本 **11,723**） | **Rustへ移植（最大の山）** |
| `converter/` | 業務の中核（28本） | **8,864** | Rustへ移植 |
| `app/` | 待ち受けとAPIの口（9本） | **1,307** | Axum へ |
| 入口スクリプト | `bridge.py` `server.py` `start_app.py` ほか7本 | （上記外） | Rust本体に吸収 → 廃止 |
| `scripts/` | 保守用6本（アイコン・点検・写し直し ほか） | 834 | 一部は移行後も残す（Rust化は任意） |
| `tests/` | 試験19本 | **6,922** | **Rust試験へ書き直し＋突き合わせ試験の土台** |
| `app/static` `app/templates` | 画面（JS 2,329／CSS 564／HTML 594） | 3,487 | **そのまま維持**（1行も書き直しません） |
| `src-tauri/` | 外枠（既存） | 1,221 | 土台として育てる |

**Rustへ書き直す量：約 21,900行（Python）＋ 試験 6,922行。**
**書き直さない量：画面 3,487行（HTML/CSS/JS）。**

### 追加パッケージは本当に0個

```
requirements.txt → （ありません）
使っているもの：http.server / sqlite3 / zipfile / xml.etree / csv / logging /
                subprocess / tempfile / threading / ctypes
```

試験（`tests/test_convert.py:583`）が `openpyxl / xlrd / pandas / numpy / flask` の
混入を**禁じて見張っています**。つまり現状は「標準ライブラリだけ」という縛りの中で
xlsxの読み書き・グラフ作成まで自前で書いてある状態です。

> **移行で効くところ：** ラインPCに追加ライブラリを入れられないという制約は、
> Rust では**ビルド時に実行ファイルへ畳み込まれる**ので消えます。縛りのために
> 自前で書いた部分（xlsx読み・OOXMLグラフ・SVGグラフ）は、移行後は**好きな
> クレートを使ってよい**ことになります。ただし後述のとおり、**xlsx読みだけは
> 自前実装の移植を勧めます**（§5）。

---

## 2. 機能一覧（画面から見たもの）

タブは5つ。既定は **板集計**。

| タブ | 何をするか | 支えている Python | APIの口 |
|---|---|---|---|
| **変換** | xlsx（日報ブック）を入れると、日報管理ツールと同じCSVを書く | `converter/run.py` + **`vendor/` 全部** | `/api/input*` `/api/job*` |
| **機側データ集計** | 1冊の全シートから `_機側` シートを拾って集計・CSV | `converter/tally.py`(1,429) `books.py` `cells.py` `totals.py` `stop_reasons.py` | 同上 |
| **板集計** | 参照パスの日報CSVを日付範囲でまとめ、グラフ・Excel/CSV出力・**ロットを探す**・**日報を見る** | `plate_source.py` `plate_graph.py` `plate_out.py` `plate_lot.py` `plate_paper.py` `xlsx_out.py` `report_db.py` | `/api/plate*` |
| **速報** | all-tools が書いた JSON を読んで、ライン速報を全画面表示 | `flash_report.py` | `/api/flash` |
| **設定** | 参照パス・置き場所・配布設定 | `user_settings.py` `distribution.py` `app_config.py` | `/api/settings` `/api/distribution` `/api/open` |

APIの口は**全部で27**（`app/routes/`）:

```
GET  /  /favicon.ico  /api/health  /api/diagnostics  /api/input  /api/plate  /api/flash  /api/settings
POST /api/alive  /api/shutdown  /api/input/{scan,begin,add,dropped,clear}
     /api/job/start  GET /api/job  POST /api/job/cancel
     /api/plate/{graph,export,lots,lots/export,paper}
     /api/screen/{claim,release}  /api/settings  /api/open  /api/distribution
```

### 画面に出ない、しかし外せない仕掛け

ここを落とすと「動くけれど現場で困る」ものになります。

| 仕掛け | ファイル | 何をしているか |
|---|---|---|
| 仕事の進み具合 | `jobs.py`(507) | 別スレッドで変換、進捗・取り消し・結果の持ち回り |
| ひとりだけ起動 | `launch_guard.py` `launch_marker.py` `screen_lock.py` | 二重起動を止める（ミューテックス／目印ファイル） |
| 放っておくと終わる | `idle_exit.py` `awake_clock.py` | 画面が閉じたら20秒待って終了、眠りからの復帰を見る |
| 起動中の画面 | `boot_screen.py` | 準備中の見た目 |
| 記録 | `logging_utils.py`(257) | 日ごとのログ、置き場所の設定 |
| 自己点検 | `check.py` `app_config.py` | 版ずれ・入れ子フォルダの検出（1.15.3で入れた“中身が古い”対策） |
| 配布 | `distribution.py`(322) | 設定ファイルを配る／受け取る |

---

## 3. 依存関係（何が何を呼ぶか）

```
         画面(HTML/CSS/JS 3,487行) ── そのまま残す
                 │  fetch /api/...
   ┌─────────────┴──────────────┐
   │  app/ (1,307)  待ち受けとAPIの口      ← Axum へ
   └─────────────┬──────────────┘
                 │
   ┌─────────────┴──────────────────────────────┐
   │ converter/ (8,864)                          │
   │   読み取り系 ── plate_*(1,635) flash(189) report_db(419)
   │   集計系   ── tally(1,429) books cells totals stop_reasons
   │   出力系   ── xlsx_out(535) plate_out(369)
   │   運用系   ── jobs idle_exit logging app_config check distribution …
   └──────┬───────────────────────┬──────────────┘
          │ 変換・集計だけ          │ 読み取り系は vendor を通りません
          ▼                        ▼
   ┌──────────────────┐     共有の日報 SQLite（読むだけ）
   │ vendor/ (11,723) │     参照パスのCSV・印刷HTML・速報JSON
   │ 日報管理ツールの写し│
   └──────────────────┘
```

### `vendor/` を直接呼んでいるのは11本

```
converter/tally.py   → nippou.logic.{nippou_sheet, layout, formula}, reporting.csv_export,
                       logic.reasons.classify_stop_code, db.schema.COLUMNS
converter/run.py     → nippou.db.{connection, repository.NippouRepository},
                       logic.{nippou_sheet, xlsx_sheet}, reporting.csv_export, services.summary
converter/books.py   → nippou.logic.xlsx_sheet
converter/cells.py   → nippou.logic.xlsx_sheet.NotXlsx
converter/totals.py  → nippou.logic.shift.SHIFT_BANDS
converter/stop_reasons.py → nippou.logic.stop_csv, nippou.config.{stop_master, SETTINGS}
converter/user_settings.py → nippou.user_settings
```

そこから芋づるで **45本 / 11,723行** に届きます（`import` の推移閉包）。

### 通らないもの（移植しなくてよい）

```
vendor/dbkit/access_odbc.py   (609行)  ← Access/ACE への ODBC 接続
vendor/dbkit/outbox_sync.py   (411行)
vendor/dbkit/__init__.py
```

**本ツールの経路に Access(.accdb) / ACE / COM は1つも出てきません。**
`pyodbc` も `cscript` も呼んでいません。
（ACE の制約は日報管理ツール側の話で、このツールには掛かりません。）
→ **Rust化で COM 対応は不要**です。ここは素直に楽になります。

---

## 4. いちばん大事な論点 ── `vendor/` をどうするか

`VENDOR.md` にこう書いてあります。

> 出すCSVを**日報管理ツールと1バイトも違わないもの**にするためです。
> ここを自前で書き直すと、**同じ数を2通りの道で出す**ことになり、
> ずれる余地ができます。ずれても数は出てしまうので、気づけません。

そして移行元は**まだ動いています**。

| | 写し | 移行元のいま（2026-10-27 時点の記録） |
|---|---|---|
| 版 | v3.96.0 | **4.41.0** |
| 写した48本のうち変わったもの | ― | **30本** |

**Rust へ移植するということは、この写しを捨てて、自前の第2実装を持つという
ことです。** 以後「移行元で直して写し直す」ができなくなり、向こうの変更は
**毎回Rustへ手で入れ直す**ことになります。

これは技術ではなく運用の判断なので、設計では
**①そのまま移植する ②移行元ごとRust化を待つ ③CSVの出し方を本ツール側の責任にする**
の3つを並べ、①を前提に進める形で書いてあります（`docs/Rust移行_設計.md` §2）。

**ずれない保証の作り方**は設計側に書きました ── 実物ブックを Python 版と
Rust 版の両方に通し、**出たCSVをバイトで突き合わせる**試験（ゴールデンマスター）
を、移植より先に用意します。

---

## 5. 移植で気をつけるところ（調べて分かった落とし穴）

| 箇所 | 落とし穴 | 根拠 |
|---|---|---|
| **xlsx のセル読み** | 文字列の**ふりがな（`<rPh>`）を値に混ぜてはいけない**。混ざると `A1` が `集計シュウケイ` になり、機側シートが1枚も拾われない（実際に起きました） | `converter/cells.py` 冒頭 |
| 同上 | 既成クレート（calamine 等）が `rPh` をどう扱うかは**保証されない** → **自前の最小リーダを移植する**ほうが安全 | 上と同じ理由 |
| **xlsx の書き出し** | ネイティブグラフ（第2軸・円グラフ）を**手組みのOOXMLで**書いている。既成クレートはグラフの作りが違うので、**そのまま文字列生成を移植**するのが早くて安全 | `converter/xlsx_out.py`(535) |
| **日付の並び** | 日付は `2026年11月17日` 形式も来る。文字列順だと 1日 が 19日 の後ろに来る（直しました） | `plate_source.sort_date` |
| **使い捨てSQLite** | 変換は「xlsx → 明細 → 保存 → 集計を作り直す → CSV」という流れで、**途中に使い捨てDBを挟む**。スキーマは写しの `db/schema.py` | `converter/run.py` 冒頭 |
| **共有の日報DB** | 読むだけ。UNCパス・他プロセスが書いている最中・読み取り専用で開く | `converter/report_db.py` |
| **ポートを開かない経路** | デスクトップ版は**ソケットを1つも開かない**（標準入出力）。CI に「ポートを1つも開かずに通るか」という試験がある | `bridge.py`、`scripts/ポート無しで通るか見る.py` |
| **版の一致** | `config/app.json` / `tauri.conf.json` / `Cargo.toml` / `Cargo.lock` の版が揃っていないと CI が落ちる | `src-tauri` の試験 |

---

## 6. 調査でやったこと（再現できるように）

```
行数        find … -name "*.py" | xargs wc -l
APIの口     grep -rhn "@bp\.\(get\|post\)(" app/routes/*.py
写しの依存  自前コードの import を AST で拾い、推移閉包を取る
Access経路  grep -rn "dbkit|access_odbc|pyodbc|accdb" app converter → 0件
```
