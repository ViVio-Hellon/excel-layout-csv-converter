# Python は外しました(1.28.0)と、戻し方

配布物にも、リポジトリにも、**Python は1行もありません**。画面も変換も
機側データ集計も設定も、`ExcelCsvConverter.exe` の中(Rust)にあります。

## 何を外したか

| まとまり | 何だったか | いまはどこ |
|---|---|---|
| `start_app.py` `boot_server.py` `launch_guard.py` `process_manager.py` | 起動・起動待ち画面・多重起動・停止 | `src-tauri/src/main.rs` と `core/src/{browser,control,place}.rs` |
| `bridge.py` | 窓/ブラウザ版からの呼び出しを受ける橋 | **要りません**(口は Rust の Router 1つ) |
| `app/`(9本) | 画面の口27 | `core/src/router.rs`(+ `guard` `shell` `screen_lock`) |
| `converter/`(29本) | 設定・ログ・仕事・取り込み・配布設定・停止内訳・板集計など | `core/src/*.rs`(`settings` `jobs` `intake` `distribution` `stop_reasons` …) |
| `vendor/`(48本) | 日報管理ツール v3.96.0 の写し | 共通部品 `nippou-core`(1.29.0 から `vendor/nippou-core` に写してあります) |
| `tests/`(28本) | Python 側の試験と突き合わせ | Rust の試験(`cargo test`)と**正解データ**(`tests/golden`) |

**Access の読み書き(cscript → VBScript → ADODB → ACE)は残しています** ──
`core/src/access.rs` が、写しと同じ手順の VBScript を書いて `cscript.exe`
に渡します(伝送用ファイルが `.sqlite3` のときは、そちらを先に読みます)。

## 戻し方(すぐ戻せます)

外す直前のコミットを、**ブランチ `python-last`** として残してあります。

```bat
rem 中身を見るだけ(いまの作業はそのまま)
git fetch origin python-last
git switch --detach origin/python-last

rem その版の exe を作る(Python も要ります)
cd src-tauri && cargo build --release

rem 戻すなら(相談のうえで)
git switch -c 戻す origin/python-last
```

- **all-tools が非公開になると、この版はそのままでは作れません** ──
  `python-last` は共通部品を all-tools から git で取りに行くためです。
  そのときは main の `vendor/nippou-core` を置き、`src-tauri/core/Cargo.toml` の
  `nippou-core` を `{ path = "../../vendor/nippou-core" }` に替えて作ります
- `python-last` は **1.27.0 の最後**です(画面の口はもう Rust ですが、
  Python 側も残っていて、両方で動かせます)
- その版では `python -m unittest discover -s tests` が通ります
  ── 突き合わせ試験(Python版と Rust版の答えくらべ)もそこにあります
- いまの版との出力の違いは `tests/golden/前の版/` と `今の版/` で
  見られます(違いは日報 4.54.5 で変わったところだけ)

## 現場で確かめるとき

Python の入っていない端末に、配布フォルダをそのまま置いて
`Start.vbs` をダブルクリックしてください。**何も入れずに動きます。**
