---
name: rust-spirytus-webquery-development
description: Develop and maintain the Rust SpirytusWebQuery web application (Axum, Oracle via the oracle crate, MySQL via SQLx, vanilla-JS SPA), following its read-only query, API compatibility, access-log and migration conventions. Use for changes to this project or when the user explicitly requests its conventions.
---

# Rust SpirytusWebQuery の開発・保守

このスキルは Rust SpirytusWebQuery の開発・保守に適用する。実装は変更され得るため、作業前に対象コードと `README.md`、`docs/技術仕様書.md` を確認する。ユーザーの新しい指示を優先し、既存の未コミット変更を保持する。画面・SQL の仕様は移行元の `SpirytusWebQuery`（C#）が参照可能なら確認する。構成の方針は RustPCDT に合わせる。

## 構成

- Rust / Axum / Tokio。Spirytus（Oracle）は `oracle` クレート、General・PCDT（MySQL）は SQLx。画面は `static/` の HTML・JS・CSS で、ビルド時に実行ファイルへ組み込まれる。理由なくフレームワークを変更しない。
- DB の実行は `Databases::query` に集約する。新しい SQL もこれを通し、読み取り専用トランザクション・タイムアウト・SQL ログを維持する。
- 入力値は必ず `Sql` ビルダーの `bind` でバインド変数として渡す。SQL への文字列連結はしない（固定値のみ可）。
- このアプリは照会専用である。更新系の SQL や書き込み可能なトランザクションを追加しない。汎用クエリの SELECT / WITH 制限と最大行数を緩めない。

## API と画面

- Excel の WebQuery やマクロが既存 API を使うため、移行元のパス、パラメーター名、JSON の camelCase のキー、`/api/general/table` の HTML 形式（`id='swqTable'`）を変更しない。追加は互換性を保って行う。
- エラーは `ApiError`（`{"error": ...}`）で返し、DB エラーの種類に応じたステータスを維持する。`/api/general/table` だけはエラーも HTML で返す。
- 新しい画面は `PAGE_PATHS`、`index.html` のメニューとセクション、`app.js` の `PAGES` / `TITLES`、`pages.js` の初期化関数、`main.rs` の画面表示ログの許可リスト、README を揃えて更新する。
- 表は `renderTable` を使い、件数・絞り込み・ページングを揃える。ID は文字列として扱い、数値は右揃えにする。
- Oracle がない環境では、Playwright のルートモックで Oracle 系 API の応答を差し替えて画面を確認する。Oracle での動作は未確認であることを報告する。

## ログと運用

- アクセスログ（`src/access_log.rs`）は RustPCDT と同じ形式・ローテーションを維持する。クエリ値、リクエスト本文、SQL のバインド値、DB のパスワードを記録しない。
- 既定の待受はローカルホスト。認証がないため、LAN 公開の条件（`ALLOW_INSECURE_LAN=1` と特定 IP の指定）を無断で緩めない。
- `.env` や接続情報をコミットしない。Git のコミット・プッシュはユーザーの指示に従う。
