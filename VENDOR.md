# 写し(`vendor/`)は外しました(1.28.0)

日報管理ツール v3.96.0 の写しは、**もうこのリポジトリにありません**。
同じ処理は共通部品 **`nippou-core`**(all-tools の `crates/nippou-core`)に
1つだけ置き、`src-tauri/core/Cargo.toml` がコミットを固定して参照します。

```toml
nippou-core = { git = "https://github.com/ViVio-Hellon/all-tools",
                rev = "0d50a15a5d8ae4ae420b5bd83645ca3abaa11803" }
```

- **版を上げるときは、突き合わせを通してから**(`cargo test -p xlcsv-core
  --test golden`)。出すCSVが1バイトでも変われば試験が落ちます
- 写しそのものを見たいときは、ブランチ `python-last`(1.27.0 の最後)に
  `vendor/` が残っています ── `docs/残っているPython.md`
- 出力には作業者名・納入先が入ります。**人に渡さない**ことは変わりません
