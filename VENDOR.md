# 共通部品の写し(`vendor/nippou-core`)

日報の処理(xlsx → 明細 → 集計 → 停止分類 → CSV)は、all-tools の共通部品
**`nippou-core`** が持っています。all-tools は非公開になり取りに行けなくなるので、
**ソースをここへ写して**使います(1.29.0 から。それまでは git の依存でした)。

| | |
|---|---|
| 元 | `https://github.com/ViVio-Hellon/all-tools` の `crates/nippou-core` |
| 写したコミット | `04173ff669f02dfce602c55e272d4705710b21a9` |
| 部品の版 | 0.2.0(日報 4.55.0 の動き) |
| 写していないもの | `golden/` `tests/` `examples/`(元の試験と見本。組み立てには要りません) |
| 指紋 | `vendor/nippou-core.sha256` |

## 写しは直しません

直すときは **all-tools で直して、写し直します**。写しに手を入れると
`cargo test -p xlcsv-core --test vendored` が落ちます。この試験は、

- 記録した指紋と、いつも比べます
- 元が読めるときは、元のコミットそのものとも比べます
  (読めなければ、指紋とだけ比べます)

## 写し直し方

all-tools を手元に置き(`../all-tools`)、リポジトリの根で(Git Bash でも動きます):

```bash
R=<新しいコミット番号(40桁)>
rm -r vendor/nippou-core
git -C ../all-tools archive $R crates/nippou-core | tar -x -C vendor --strip-components=1 \
  --exclude=crates/nippou-core/golden --exclude=crates/nippou-core/tests \
  --exclude=crates/nippou-core/examples
( cd vendor/nippou-core
  echo "# 元: https://github.com/ViVio-Hellon/all-tools crates/nippou-core <版>"
  echo "# commit $R"
  find . -type f | sed 's|^\./||' | LC_ALL=C sort | xargs sha256sum
) > vendor/nippou-core.sha256
```

そのあと、上の表のコミット番号と版を直し、`cargo test -p xlcsv-core` を通します。
**出すCSVが1バイトでも変われば `--test golden` が落ちます** ── 落ちたら替えずに、
どのファイルのどの列が変わったかを先に確かめてください。

## 前の写し

日報管理ツール v3.96.0(Python)の写しは 1.28.0 で外しました。見たいときは
ブランチ `python-last` にあります(`docs/残っているPython.md`)。
