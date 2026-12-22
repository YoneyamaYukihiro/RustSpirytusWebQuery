# Rust SpirytusWebQuery

Java 版 SpirytusWebQuery を参照して移行中の Rust 実装です。Axum / Tokio を使い、Spirytus（Oracle）は `oracle` クレート、SWQ・General・PCDT（MySQL）は SQLx で接続します。Java 版の一部機能は未移植です。構成や API の詳細は [技術仕様書](docs/技術仕様書.md) を参照してください。

## 起動

1. Rust と Cargo を用意します。
2. Spirytus（Oracle）を使う場合は、実行する PC に **Oracle Instant Client**（Basic または Basic Light、64 bit）を入れ、そのフォルダーを `PATH`（Linux は `LD_LIBRARY_PATH`）に追加します。入っていない場合も起動はできますが、Oracle を使う画面・API は `DPI-1047` のエラーを返します。ビルドには Instant Client は不要です。
3. `.env.example` を `.env` にコピーし、各 DB の接続先・ユーザー・パスワードを設定します。使わない DB の設定は削除してかまいません（その DB を使う画面は「未設定」のエラーになります）。MySQL の URL に含まれる特殊文字はパーセントエンコードしてください。
4. `cargo run --release` を実行し、`http://127.0.0.1:5100` を開きます。終了は Ctrl+C です。

DB ユーザーには**参照（SELECT）権限だけを持つユーザー**を使ってください。アプリは全ての SQL を読み取り専用トランザクションで実行し、汎用クエリも `SELECT` / `WITH` 以外を受け付けませんが、DB 側の権限が最終的な防御になります。

移行元と同じくログインはありません。既定ではローカルホストでのみ待ち受けます。Excel の WebQuery など他の PC から使う場合は、`.env` の `BIND_ADDRESS` にこの PC の社内向け IP アドレスとポートを指定し、`ALLOW_INSECURE_LAN=1` を設定して起動します。`0.0.0.0` や `::` のような全インターフェース指定は使用できません。**LAN に公開すると、到達できる全員が認証なしで設定済み DB に任意の SELECT を実行できます。** 社内の限られた範囲で使い、インターネットに公開しないでください。

## 画面

| パス | 画面 | 主な DB |
|---|---|---|
| `/` | ホーム | — |
| `/general` | General クエリ（任意の SELECT、CSV 出力） | 全 DB |
| `/swq/lot` | ロット照会（ロット状態・イベント履歴・オーバン履歴） | Spirytus |
| `/swq/pken` | 不良品照会（WF 別の P 検結果、0TE1/0TE2 を強調） | Spirytus |
| `/swq/scrap` | スクラップ照会（ロット／チップ） | Spirytus |
| `/swq/timechart` | タイムチャート（標準タイムチャート・ロット状態・作業終了） | PCDT・Spirytus |
| `/swq/map` | ウェーハマップ | Spirytus |
| `/swq/wfmap` | WF マップ（外観検査待ち・汎用クエリ・WP 一覧・WP イベント） | Spirytus ほか |
| `/swq/ilmmap` | ILM マップ（チップマップ・ポイント WP 時刻・処理時刻） | Spirytus |
| `/admin/dbhealth` | DB 接続確認状況 | 全 DB |
| `/admin/actionhistory` | アクション履歴 | General |

照会画面では対象 DB（Spirytus 本番・開発・PAT）を選べます。

## Excel WebQuery からの利用

Excel の「データ → Web から」や既存のマクロ（`SWQ_ExcelWebQuery.xlsm`）では URL のホストとポートを、このサーバーに合わせて変更してください。SQL の制限など移行元との差異があるため、既存マクロでの動作確認が必要です。

```
http://<サーバー>:5100/api/general/table?schema=spirytus&sql=SELECT%20*%20FROM%20spirytus.m_wp
```

`/api/general/table` は `id="swqTable"` の HTML 表を返し、エラー時も HTML（`ERROR: ...`）で返します。件数が上限を超えた場合は途中結果を返さず、表内にエラーを返します。`schema` は `spirytus`（既定）、`spirytus_deve`、`spirytus_pat`、`swq`、`general`、`pcdt` です。SQL は URL エンコードしてください。長い SQL は `POST /api/general`（JSON）を使えます。

Java 版の `/SWQ` も GET とフォーム POST に対応します。`schema` は `swq` / `trn01` / `trn01d` / `trn01t` です。現在利用できる `procedure` は `MapInfo`（`size`, `reverse`）、`WfMap` / `WfMapSimple`（`sbid`, `pdid`, `wfid`, `disp`）、`ChipSummary` / `ChipSummarySimple`、`LotTimeChart` / `LotStatus`（`sbid`, `pdid`, `flowtype`）、`MasterWpList`、`AppUse`、`MasterRecipeList`、`ProductLotList`、`PdTraveler`、`WpEventHistory`、`ObanHistory`、`GaikanInspection` です。旧形式の `sql` による SELECT も利用できます。未移植の `procedure` はエラーを返します。Java 版と完全互換ではなく、実 DB や既存 Excel との照合が必要です。

## API

全ての API は JSON を返します（`/api/general/table` を除く）。エラーは `{"error": "..."}` とステータス（入力誤り 400、該当なし 404、照会件数超過 422、DB 未設定 503、タイムアウト 504、DB エラー 500）です。照会 API はクエリパラメーター `target`（`spirytus` / `spirytus_deve` / `spirytus_pat`、既定 `spirytus`）で DB を切り替えられます。日時は `YYYY/MM/DD HH:MM:SS` または `YYYY-MM-DD HH:MM:SS`（時刻省略可）で指定します。不良品・スクラップ照会の終了日は日付のみならその日全体、日時指定なら指定秒まで含みます。

| メソッド・パス | 必須パラメーター | 内容 |
|---|---|---|
| `GET /api/general` | `sql` | 汎用クエリ。`schema` で DB を指定。`columns`・`rows`・`count`・`truncated` を返す |
| `POST /api/general` | 本文 `{"schema","sql"}` | 同上（Rust 版で追加） |
| `GET /api/general/table` | `sql` | 汎用クエリの HTML 表（Excel WebQuery 用） |
| `GET /api/lot` | `sbId` と、`pdId` または `lotId` | ロット一覧（`pdId` は前方一致、`lotId` は部分一致） |
| `GET /api/lot/status` | `sbId`, `lotId` | ロット状態（該当なしは 404） |
| `GET /api/lot/history` | `sbId`, `lotId` | ロットイベント履歴 |
| `GET /api/lot/oban` | `sbId`, `lotId` | オーバン履歴 |
| `GET /api/master/pd` | `sbId` | PD 一覧（Rust 版で追加、入力候補用） |
| `GET /api/pken` | `lotId` | P 検結果（`wfId`, `sDate`, `eDate` で絞り込み） |
| `GET /api/pken/wflist` | `lotId` | P 検 WF 一覧 |
| `GET /api/scrap` | `sDate`, `eDate` | スクラップ一覧（`pdId`, `prFlag`） |
| `GET /api/scrap/chip` | `sbId`, `sDate`, `eDate` | チップスクラップ一覧（`pdId`, `prFlag`） |
| `GET /api/timechart` | `lineId`, `sbId`, `pdId` | 標準タイムチャート（PCDT） |
| `GET /api/timechart/lotstatus` | `sbId`, `pdId` | ロット状態一覧（`flowType` P / それ以外） |
| `GET /api/timechart/workend` | `sbId`, `pdId` | 工程別作業終了時刻 |
| `GET /api/map/chip` | `sbId`, `wfId` | チップ状態（`lotId` は任意） |
| `GET /api/map/layout` | `screenSizeId` | マップレイアウト |
| `GET /api/map/screen-size` | `pdId` | SWQ の機種マスタからスクリーンサイズを取得 |
| `GET /api/map/gaikan` | — | 外観検査待ち WF 一覧 |
| `GET /api/map/wp` | — | WP 一覧 |
| `GET /api/map/wp/event` | `wpId`, `startDate`, `endDate` | WP イベント履歴 |
| `GET /api/map/ilm/point` | `wfId` | ILM ポイント WP 時刻（`sbId`, `lotId`） |
| `GET /api/map/ilm/proc` | `wfId` | ILM 処理時刻（`sbId`, `lotId`） |
| `GET /api/admin/db` | — | DB 設定一覧（パスワードは返さない） |
| `GET /api/admin/db/{name}/check` | — | 接続確認（`timeout` 3〜120 秒） |
| `GET /api/admin/action-history` | — | アクション履歴（`limit` 1〜5000、既定 500） |

## アクセスログ

RustPCDT と同じ形式で、HTTP リクエストの日時（UTC）・接続元 IP・画面名・メソッド・ルート・応答ステータス・処理時間と SQL 実行ログを、既定では起動時の作業フォルダーにある `logs` に保存します。SQL とアクセスは同じリクエスト ID で関連付けます。SQL はプレースホルダーを含む文で、バインド値は記録しません。**ただし汎用クエリでは利用者が入力した SQL 文そのものが記録されます。** URL のクエリ値、リクエスト本文は記録しません。サーバーの起動と通常停止も記録します。

現在のログは `access.log` に追記し、設定サイズに達すると `Access.YYYYMMDD_HHmmss.log`（UTC）に退避します。

| 環境変数 | 既定 | 内容 |
|---|---:|---|
| `ACCESS_LOG_DIR` | `logs` | 出力先。相対パスは起動時の作業フォルダーを基準とする |
| `ACCESS_LOG_FILE_NAME` | `access.log` | 現在のログファイル名。パスを含まない `.log` で終わる名前 |
| `ACCESS_LOG_MAX_SIZE_MB` | `10` | 1 ファイルの最大サイズ（MiB、1 以上） |
| `ACCESS_LOG_MAX_FILES` | `0` | 現在のファイルを含む保持数。`0` は自動削除しない |

## その他の設定

| 環境変数 | 既定 | 内容 |
|---|---:|---|
| `DB_TIMEOUT_SECONDS` | `15` | 接続・SQL 実行のタイムアウト（秒） |
| `GENERAL_QUERY_MAX_ROWS` | `100000` | 汎用クエリの最大行数。超えた分は切り捨て、画面と `truncated` で通知 |
| `QUERY_MAX_ROWS` | `100000` | その他の照会の最大行数。超過時は途中結果を返さず 422 を返す |
| `BIND_ADDRESS` | `127.0.0.1:5100` | 待受アドレス |
| `ALLOW_INSECURE_LAN` | `0` | `1` でループバック以外の待受を許可 |

## 移行状況

Java 版の一部を移植しています。**今回追加した Java 互換機能は Oracle・SWQ の実 DB と既存 Excel で未検証です。** 主な差異は次のとおりです。

- 入力値は全て SQL のバインド変数で渡します（移行元は多くの照会で文字列連結）。
- ロット照会は `pdId`（前方一致）と `lotId`（部分一致）のいずれかを必須にしました。ロット状態の列名を他の SQL で使われている列名に合わせて修正しました（実 DB では未確認）。
- 不良品照会の `wfId` 絞り込みを適用しました（移行元は受け取るだけで未使用）。
- ウェーハマップは SWQ の機種マスタからスクリーンサイズを取得します。ILM チップマップはスクリーンサイズ ID を指定します。
- Java 版の ILM サマリー・異物マップ・重ね合わせ、機種別スクラップ・P 検集計、在庫・出荷戻し、ILM ファイル取込、バッチ処理、アクション履歴登録は未移植です。
