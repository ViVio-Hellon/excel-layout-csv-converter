# Rust移行 ── 設計

**調査は `docs/Rust移行_調査.md`。** この文書は手順3（Rustへの移行設計）です。
実装はまだ1行も入れていません。**§2 の判断**だけ決めてもらえれば、§5 の第0段から
始められます。

---

## 1. できあがりの形

```
ExcelCsvConverter.exe   ← これ1つ。Python を入れない端末で動く
  ├─ 窓(Tauri/WebView2)  ← いまの src-tauri を育てる
  ├─ Axum (127.0.0.1 の空きポート、外から繋げない)
  ├─ 画面(HTML/CSS/JS)   ← **実行ファイルに畳み込む**。中身は今のまま
  ├─ 業務のところ         ← converter/ + vendor/ を移植したもの
  └─ SQLite (rusqlite, bundled)  ← 既存の日報DBをそのまま読む
```

配るものは **exe 1つ + `config/`**（設定の雛形）だけになります。
いまの `app\ converter\ vendor\ *.py` は**配布物から消えます** ── 「exe だけ
新しくて中身が古い」という事故（1.15.x で対処したあれ）が**構造ごと無くなります**。

### 画面の運び方（ここだけ方針書と読み合わせが要ります）

いまのデスクトップ版は**ソケットを1つも開きません**（Tauri が Python を子プロセスに
して標準入出力でやりとり）。工場のPCでポートを開かないのは利点なので、
**Axum は開くが、外からは繋がらない形**にします。

| | やり方 | 使うところ |
|---|---|---|
| **既定** | Axum を `127.0.0.1:0`（空きポートを OS に選ばせる）で待ち受け、窓はその URL を開く | ふだんの使用 |
| 予備 | 同じ `Router` を**ネットワークを通さず**呼ぶ（`tower::Service` を直接叩く／Tauri の custom protocol） | 「ポートを開かない」が要るとき・CIの無ポート試験 |

同じ `Router` を2通りで呼べるので、**業務の処理は1つのまま**です
（今の `app.dispatch` が HTTP と標準入出力の両方から呼ばれているのと同じ形）。

---

## 2. 先に決めてほしいこと ── `vendor/`（写し 11,723行）の扱い

移行の半分以上がここです。調査 §4 のとおり、写しは「日報管理ツールと**1バイトも
違わないCSV**を出す」ために置いてあり、移行元はまだ版が進んでいます（写し v3.96.0 /
移行元 4.41.0）。Rust へ移すと**写し直しができなくなります**。

| | やり方 | 良いところ | 困るところ |
|---|---|---|---|
| **① そのまま移植**（既定案） | 11,723行を Rust に移す。以後は移行元の変更を手で入れ直す | 方針書の完了条件を満たせる。Python が完全に消える | 以後**ずっと**追随が要る。CSVがずれたら現場の数字が狂う |
| ② 移行元ごと待つ | 先に読み取り系・画面・運用だけ Rust にし、変換の中核は移行元のRust化に合わせる | 二重管理が起きない | Python が当面残る（方針書の禁止事項に当たる） |
| ③ 本ツールの責任にする | 「日報管理ツールと一致」をやめ、CSV仕様を本ツール側で決める | 追随が要らなくなる | **一致の保証を捨てる**。業務上たぶん不可 |

**この設計は①で書いてあります**(2026-12 に決定)。

### 写しの Rust 版は **all-tools の共通部品** に作ります

```
ViVio-Hellon/all-tools
  crates/nippou-core/        ← 日報の処理の Rust 版。**ここに1つだけ**
        ▲
        │ 組み込んで使う(このリポジトリは呼ぶだけ)
        │
ViVio-Hellon/excel-layout-csv-converter
  src-tauri/core/            ← 画面の口・板集計・機側データ集計 …
```

> 1.29.0 から、組み込み方は git の依存ではなく**写し**(`vendor/nippou-core`)です。
> 直すのは all-tools だけ、は変わりません(`VENDOR.md`)。

同じ計算を2か所で別々に移植すると、**ずれても数は出てしまいます**
(`VENDOR.md` の理由がそのまま当てはまります)。いま Python で
`vendor/` を呼んでいるところは、**共通部品ができるまで Python のまま**
動かします。

①でずれを防ぐ土台（**移植より先に作ります**）:

```
実物ブック ─┬→ いまの Python 版 ─→ CSV(A)
            └→ 移植した Rust 版 ─→ CSV(B)
                      A と B を **バイトで** 突き合わせる
```

実物ブック・実物CSVは**リポジトリに入れません**（従来どおり）。端末のローカル
フォルダを指して回す道具として `scripts/突き合わせ.ps1`（仮）を作ります。

---

## 3. 何をどのクレートでやるか

ラインPCへ入れるものは増えません（**ビルド時に実行ファイルへ畳み込まれます**）。
オフライン実行は問題なし。ビルドは CI（ネットワークあり）で行います。

| やること | いまの Python | Rust | 補足 |
|---|---|---|---|
| 待ち受け・ルーティング | 自前 `http.server` | **axum** + tokio | 方針書の第一候補どおり |
| 画面の配信 | ファイルを読む | **rust-embed** | 実行ファイルに埋め込む |
| 窓 | Tauri（既存） | そのまま | WebView2 は Windows 同梱 |
| SQLite | `sqlite3` | **rusqlite**（`bundled`） | 既存DBをそのまま読む。読み取り専用で開く |
| JSON | `json` | **serde / serde_json** | 速報JSON・APIの返し |
| xlsx を読む | `zipfile` + `xml.etree`（自前） | **zip + quick-xml で自前移植** | **calamine は使いません** ── ふりがな(`rPh`)の扱いが保証されないため（調査 §5） |
| xlsx を書く（グラフ付き） | 手組みOOXML | **zip + 文字列生成**（そのまま移植） | `rust_xlsxwriter` はグラフの作りが違うので使いません |
| CSV | `csv` | **csv クレート**（または自前） | **BOM付きUTF-8（`utf-8-sig`）を保つ**こと |
| 日付 | `datetime` | **time**（または chrono） | `2026年11月17日` 形式の解釈を移植 |
| 記録 | `logging` | **tracing** + ファイル出力 | 日ごとのファイル名を踏襲 |
| 二重起動・終了監視 | `ctypes`（Win32） | **windows クレート** | 名前付きミューテックス |
| ファイルを開く | `os.startfile` | `ShellExecuteW`（windows クレート） | 「日報を見る」「置き場所を開く」 |
| 並行処理（変換の進捗・取り消し） | スレッド + 状態 | **tokio::task** + `watch` / `CancellationToken` | `jobs.py` の置き換え |
| Parquet（将来） | ― | `parquet` + `arrow`（必要になったら） | いまは使いどころが無いので入れません |

**COM / ODBC / ACE は不要**（調査 §3）。

---

## 4. モジュールの対応表

```
src-tauri/src/
  main.rs            窓・置き場所・入れ子検出        ← 既存1,221行を土台に
  server/            Axum の Router と27の口        ← app/ (1,307)
    routes/{input,job,plate,flash,settings,health,screen}.rs
  domain/
    xlsx/            読み（rPh対策込み）            ← cells.py books.py + vendor/logic/xlsx_sheet.py
    tally/           機側データ集計                 ← tally.py(1,429) totals.py stop_reasons.py
    plate/           板集計・グラフ・ロット検索      ← plate_*.py (1,635)
    flash.rs         速報                           ← flash_report.py(189)
    report_db.rs     共有日報DBを読む               ← report_db.py(419)
    out/             CSV・xlsx（グラフ）書き出し     ← xlsx_out.py(535) plate_out.py(369)
    nippou/          **写しの移植**                 ← vendor/ (11,723)
  ops/
    jobs.rs  logging.rs  settings.rs  distribution.rs  guard.rs  idle.rs  check.rs
                                                   ← jobs/logging_utils/user_settings/
                                                      distribution/launch_*/idle_exit/check
app/static  app/templates                          ← **変えません**（埋め込むだけ）
```

APIの口・リクエスト/レスポンスの形・画面のJSは**1つも変えません**。
変えたらそこが移行の失敗になります（方針書 §3）。

---

## 5. 段取り（機能単位で、動く状態を保ったまま）

各段は「**Python版と同じ入力で同じ出力**」を確かめてから次へ進みます。
移行中は Python が残りますが、**最後の第5段で配布物から消します**（禁止事項の
「混在構成を最終成果物として残さない」は、ここで満たします）。

| 段 | やること | 規模 | 終わりの見分け方 |
|---|---|---|---|
| **第0段 土台** | Axum + rust-embed + 設定/ログ/二重起動/終了監視。画面は**今のまま**出る。業務APIは Python へ中継 | 約1,500行 | 画面が Rust だけで出る。27の口は中継で全部通る |
| **第1段 読み取り系** | 板集計・ロット検索・速報・日報DB・「日報を見る」 | 約2,300行 | 同じ参照パスで、グラフ・CSV・検索結果が Python 版と一致 |
| **第2段 出力系** | CSV と xlsx（ネイティブグラフ・第2軸・円グラフ） | 約900行 | 出した xlsx が Excel で同じに見え、CSV はバイト一致 |
| **第3段 集計系** | xlsx読み（rPh対策）＋機側データ集計 | 約2,100行 | 実物6冊で CSV がバイト一致 |
| **第4段 変換の中核** | `run.py` ＋ **写しの移植**（使い捨てSQLite・集計・停止分類・凡例） | **約12,000行** ← 山 | 実物ブックの CSV 24本が**バイト一致** |
| **第5段 片付け** | **ランチャー連携(連携契約 v1)** → 画面の口を Rust へ → Python を配布物から外す。単一EXE。Python 無し端末で確認 | ― | 契約確認が全項目合格し、完了条件（§7）を全部満たす |

第0段を先にやる理由は、**ここが終われば毎日の仕事は Rust の exe で回り始める**
からです（中身は中継でも、配る形は最終形）。第4段は長いので、その間も現場は
止まりません。

---

## 6. 試験のやり方（省略しません）

| 層 | いま | 移行後 |
|---|---|---|
| 単体 | Python 試験 6,922行 / 489本 | **Rust の `#[test]` へ書き直す**。段ごとに移す |
| 突き合わせ | ― | **Python 版と Rust 版に同じ入力 → 出力をバイト比較**（§2）。第1〜4段の受け入れ条件 |
| 画面の契約 | `test_screen_contract.py`（タブ・項目の取り決め） | そのまま Rust 側へ。**HTML/JSを変えていないこと**の見張り |
| 無ポート | `scripts/ポート無しで通るか見る.py` | Router 直叩きで同じ試験 |
| 版の一致 | `cargo test --locked` | そのまま |
| 端末確認 | 手で | **Python 未導入のWindowsで起動 → 変換 → CSV照合**（完了条件） |

試験を**先に**書きます（移植してから試験を書くと、移植の誤りを試験が追認します）。

---

## 7. 完了条件（方針書 §5 との対応）

| 方針書の条件 | どこで満たすか | 確かめ方 |
|---|---|---|
| Python 依存が無い | **できました(1.28.0)** | 配布フォルダに `*.py` が0本。exe 単体で起動(Actions も Python 無しで通ります) |
| Flask 依存が無い | （もともと無し） | `requirements.txt` ごと廃止 |
| Rust製EXEからブラウザ画面を起動 | 第0段 | 窓が出る／既定ブラウザでも開ける |
| 既存機能がすべて動く | 第1〜4段 | 27の口・5タブ・突き合わせ試験 |
| 既存SQLiteデータを維持 | 第1段 | 既存DBを**読むだけ**。書き換え・初期化はしない |
| オフラインで動く | 全段 | 外部通信は元から0 |
| 依存ライブラリが組み込み済み | ビルド | `cargo build --release` → exe 1つ |

---

## 8. 危ないところと手当て

| 危なさ | 手当て |
|---|---|
| **CSVが1バイトずれる**（気づけない） | 突き合わせ試験を**移植より先に**作る（§2）。BOM・改行・丸め・空欄の扱いまで見る |
| **写しの追随が切れる**（移行元は版が進む） | §2 の判断を先に決める。①なら「移行元が変わったとき誰が入れ直すか」を運用として決めておく |
| ふりがな(`rPh`)の再発 | 自前リーダを移植。`集計シュウケイ` を**試験で固定**する |
| 既存DBを壊す | 読み取り専用で開く。書き込み経路を作らない（第1段のレビュー項目） |
| Excelのグラフが変わる | 出力xlsxをバイト比較＋実機のExcelで目視（第2段） |
| 現場が止まる | 段ごとに配れる形を保つ。第0段から配布物は最終形 |
| 作業量の読み違い | 山は第4段（約12,000行）。ここだけで全体の半分以上 |

---

## 9. いまどこか

| 段 | 状態 |
|---|---|
| §2 の判断 | **① 写しもRustへ移植する** に決まりました(2026-12)。**Rust版は all-tools の共通部品 `crates/nippou-core` として1つだけ作り**、こちらは組み込んで使います |
| **第0段 土台** | **おおむねできました(1.19.0)** ── Axum の Router / 画面の埋め込み / 窓からの呼び出し / ブラウザ版の入口 / 窓と口の記録 / 錠。突き合わせの道具も用意しました |
| **第1段 読み取り系** | **できました(1.22.0)** ── 速報・板集計の読み取り・日報を見る・**ロットを探す**。読み取り系の口は全部 Rust です |
| **第2段 出力系** | **できました(1.23.0)** ── グラフのタイル・CSV・Excel(本物のグラフ)。**板集計タブは全部 Rust です** |
| **第3段 集計系** | **できました(1.25.0)** ── xlsx読み・拾い(1.24.0)に、集計明細CSVの読み取り・停止の記号→内訳名・ライン名の当て方・直の帯(共通部品)を足しました |
| **第4段 変換の中核** | **できました(1.25.0)** ── `nippou-core` 0.1.0(`0d50a15a`)を組み込み、変換は共通部品が作ります。使い捨てSQLiteは不要に。このツールに残したのは**作業日の直し・検算・機側データ集計の材料**の3つ |
| **第5段 片付け(1)ランチャー連携** | **できました(1.27.0)** ── 連携契約 v1 に合わせました(ポート0・通知・`--status`・`--stop`・入口は exe の呼び出しだけ)。詳しくは下の「第5段(1)」 |
| **第5段 片付け(2)画面の口と Python 撤去** | **できました(1.28.0)** ── 画面の口27を全部 Rust へ移し、Python を配布物からもリポジトリからも外しました。戻し方は `docs/残っているPython.md`(ブランチ `python-last`) |

### 第0段でできたもの(1.18.0)

```
src-tauri/core/            クレート xlcsv-core ── **窓を含みません**
  src/router.rs            Axum の Router(/static/ は exe から、残りは中継)
  src/assets.rs            画面を exe に畳み込む(rust-embed)
  src/bridge.rs            Python とのやりとり(移動)
  src/pages.rs             起動中・失敗の画面(移動)
  src/place.rs             この端末の置き場所(移動)
  src/bin/serve.rs         手元で確かめる待ち受け(配りません)
```

- 窓は `call()` で**ソケットを開かずに**Router を呼びます。ブラウザ版のために
  `serve()`(127.0.0.1 の空きポート)も同じ Router を使います ── **口は1つ**
- 手元(Linux)で `cargo test -p xlcsv-core` が回ります(16件)。CI にも足しました

### 第0段でできたもの(1.19.0 追加)

```
  src/browser.rs           ブラウザ版の入口(--browser)。口は窓と同じ Router
  src/log.rs               窓と口の記録(…_shell.log)
  src/place.rs             置き場所と錠(take_instance_lock も移動)
scripts/突き合わせ.py       同じ入力で同じものが出るかを1バイトずつ見る
```

### 口を1つずつ移すやり方(1.20.0 で型ができました)

1. Python 側の決まりを**そのまま**Rust へ移す(`flash.rs`)
2. **守りは動かさない** ── Rust の口は答える前に `/api/gate` を通し、
   Python の断りをそのまま返す(言い回しも状態も変えない)
3. **突き合わせ試験**を付ける ── 同じ入力を両方に通し、出力をくらべる
   (`tests/test_flash_equivalence.py`、CI の Linux で毎回)
4. 画面(JS)は1行も変えない

### 共通部品へ寄せ終わりました(1.25.0)

| どこ | どうしたか |
|---|---|
| `tally.rs` の `line_name` | `nippou_core::lines::guess` を呼ぶだけに(**呼び名は `LS` → `機側` に変わります**) |
| `xlsx_read.rs` | `nippou_core::xlsx` の読み方をそのまま使う(ふりがな対策も向こう) |
| `totals.rs` | 直の帯は `nippou_core::sheet::SHIFT_BANDS` |
| `tally_csv.rs` | CSVの見出しは `nippou_core::csv::{DETAIL,STOP,AGGREGATE}_FIELDS`、停止の分類は `stops::classify` |
| `run.rs` | 明細 → 集計 → CSV は `sheet::parse` / `Day::summarize` / `csv::write_day` |

**写し(`vendor/`)はまだ消していません** ── 画面(Python)がいまも使っているためで、
第5段で画面の口を移したときに一緒に外します。

### もう要らなくなった「写し由来」のもの(記録)

1.24.0 までに、写しから来ている決まりが**2か所だけ** Rust に入りました。
`crates/nippou-core` ができたら、**そちらへ寄せて消します**。

| どこ | 何 | 写しのどこ |
|---|---|---|
| `core/src/tally.rs` の `line_name` | 呼び名 → ライン名(`機側`→`LS`)の表と、突き合わせ用の正規化 | `services/targets.MASTER_ALIASES`・`constants.LINE_NAMES`・`logic/line_target.normalize_line` |
| `core/src/xlsx_read.rs` | セルの道の分け方(`D12`→`D`,`12`)と行への畳み方、読めないときの断り | `logic/xlsx_sheet` の `split_ref` / `rows_of` / `NotXlsx` |

どちらも**写しを直したわけではありません**(`vendor/` は触っていません)。
同じ決まりを Rust 側にも置いた、という状態です。

### 第5段(1) ランチャー連携(1.27.0)

見本(all-lines-graph-analysis、コミット `c8ac1b9`・`66825d5`)と**同じ形**に
そろえました。契約の原本の写しは `docs/連携契約_v1.md` です。

```
src-tauri/core/src/control.rs      契約の中核(通知・state.json・--status・--stop・画面の合図)
src-tauri/core/src/app_config.rs   app_id・表示名・版(config/app.json と合わせます)
src-tauri/core/src/screen_memo.rs  覚えておくタブ(localStorage から移しました)
contract/contract_check.ps1        契約確認(ランチャー側の写し)。Actions で -Strict
contract/stdout_probe.ps1          標準出力がパイプと bat で取れるか
launcher_check.bat / launcher_stop.bat   いまの Python 版ランチャー用(§8)
app/static/js/client_state.js      画面の合図(未保存・生存・表裏)
```

| 契約 | どうしたか |
|---|---|
| §2 起動 | `exe` / `--browser` / `--launcher-protocol 1` / `--status` / `--stop`。`Start.vbs`・`start.bat`・`stop.bat` は**中身を exe の呼び出しだけ**にしました |
| §3 通知 | `progress` → `ready`(1回) / `error`。標準出力には通知だけ。**書けなくても止まりません**(`println!` は使いません) |
| §4 ポート | **ポート0だけ**。取った口をそのまま待ち受けへ渡します。`--port` は試験用。`config/app.json` の `server.port`(8741)は**もう見ません**(前の版の Python が読みます) |
| §5 `--status` | 1行の JSON(`--text` で文)。0 = 使える / 2 = 準備中 / 1 = 動いていない |
| §6 `--stop` | 0 / **3(変換中・未保存)** / 1。理由は日本語の文を1行。`--force` のときだけ中断します |
| §7 ランチャーの終了 | ツールは動いたまま(こちらからは何もしません) |
| §8 いまのランチャー | `launcher_check.bat`(`--status --text`)と `launcher_stop.bat`(`--stop %*`)。`start "" /b /wait` で待ち、`pause` は置きません |

**ready を出すのは、本体(Python)の準備ができてからです** ── 契約 §4 の
確かめ(`/api/health` の `ready` が true)に合わせるためです。待っている間は
`progress` を出します。`/api/health` は**Rust が答えます**(pid を通知と
そろえるため。ほかの項目は本体の答えをそのまま載せます)。

**`localStorage` に覚えていた値**(前に開いていたタブ)は、ポートが毎回変わると
消えるので、この端末の置き場所(`data\screen.json`)へ移しました(§4)。

### 第0段の残り(と、わざと残したもの)

1. ~~`Start.vbs` を `exe --browser` に向ける~~ ── **第5段(1)でしました(1.27.0)**。
   入口の中身は exe の呼び出しだけになり、待ち受けはポート0です
2. **設定(`user_settings`)と終了監視(`idle_exit`)は、あえて移していません。**
   どちらも Python 側の口(`/api/settings` `/api/alive`)が使っています。
   いまRustへ移すと**同じ決まりが2か所**になり、ずれる余地ができます ──
   **口ごと移す**第1段で一緒に移します
3. Python 側のログ(`_app.log`)は Python が持ったまま。第5段で1本になります
