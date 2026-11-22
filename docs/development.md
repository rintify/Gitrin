# Gitrin 開発ガイド

## セットアップ

以降のコマンドはリポジトリのルートで実行する。ここに npm プロジェクトと Cargo ワークスペースがある。

- Git 2.37 以上、Node.js 22.18 以上、Rust 1.91 以上を用意する。複数の Rust がインストールされている場合は、`rustc --version` でシェルが使うバージョンを確認する。
- デスクトップアプリのビルドには OS ごとのツールが必要。[Tauri の環境構築](https://v2.tauri.app/start/prerequisites/)
- GitHub 連携を試す場合は GitHub CLI をインストールし、`gh auth login --hostname github.com` でログインする。ローカルリポジトリの操作と自動テストには GitHub アカウントが不要。

```sh
npm ci
npm run verify
npm run tauri dev
```

`npm run verify` は Svelte の型チェック、TypeScript のユニットテスト、フロントエンドのビルド、Cargo ワークスペース全体のテストを順に実行する。Tauri のテストはフロントエンドの生成物を参照するので、先に `dist/` を作る。

GitHub Actions でも `main` への push とプルリクエストで `npm run verify` を macOS 上で実行する。

## コードの入口

| 変更対象 | 最初に読むファイル |
| --- | --- |
| 画面の切り替え、ワークツリーの切り替え、操作結果とログ | [src/App.svelte](../src/App.svelte) |
| Changes、History、Graph | [changes/Changes.svelte](../src/lib/changes/Changes.svelte)、[history/Timeline.svelte](../src/lib/history/Timeline.svelte)、[graph/Graph.svelte](../src/lib/graph/Graph.svelte) |
| Tauri のコマンドと送受信する型 | [src/lib/api.ts](../src/lib/api.ts)、[src-tauri/src/main.rs](../src-tauri/src/main.rs)、[core/src/model.rs](../core/src/model.rs) |
| ウィンドウとファイル監視 | [src-tauri/src/state.rs](../src-tauri/src/state.rs) |
| リポジトリの更新ロック、キャンセル、履歴キャッシュ | [src-tauri/src/repository_state.rs](../src-tauri/src/repository_state.rs) |
| 現在の作業状態、履歴、差分の取得 | [core/src/repository.rs](../core/src/repository.rs) |
| 更新操作の実行順序と振り分け | [core/src/operation.rs](../core/src/operation.rs)、[core/src/actions.rs](../core/src/actions.rs) |
| ステージ、追跡対象の再構築、部分コミット | [actions/index.rs](../core/src/actions/index.rs)、[core/src/patch.rs](../core/src/patch.rs) |
| 変更の破棄とゴミ箱への移動 | [actions/discard.rs](../core/src/actions/discard.rs)、[actions/worktree_files.rs](../core/src/actions/worktree_files.rs)、[changes/confirmDiscard.ts](../src/lib/changes/confirmDiscard.ts) |
| 競合ファイルの採用、マーカーの解析、選択の保存 | [actions/conflicts.rs](../core/src/actions/conflicts.rs)、[core/src/conflict.rs](../core/src/conflict.rs) |
| 履歴の書き換え、Cherry-pick と Revert | [actions/commits.rs](../core/src/actions/commits.rs)、[core/src/reword.rs](../core/src/reword.rs) |
| 範囲 Revert の対象検証と実行 | [actions/revert_range.rs](../core/src/actions/revert_range.rs) |
| Pull の取り込み方針と Push の Git コマンド | [actions/sync.rs](../core/src/actions/sync.rs) |
| Git プロセスの起動、進捗、出力解析 | [core/src/git.rs](../core/src/git.rs)、[core/src/parse.rs](../core/src/parse.rs) |
| GitHub 認証、API、プルリクエスト | [src-tauri/src/github_cli.rs](../src-tauri/src/github_cli.rs)、[src-tauri/src/github.rs](../src-tauri/src/github.rs)、[src/lib/github/](../src/lib/github/) |

操作はフロントエンドの `api.operation` から Tauri の `operation` コマンドへ届く。Tauri はウィンドウに紐づくワークツリーを解決し、同じ Git 共通ディレクトリを使うワークツリー間の更新をロックする。開いているウィンドウと実行中の処理が共有状態を保持するため、処理中に最後のウィンドウを閉じて開き直しても同じロックを使う。

コアの更新入口は `run_operation` と、その進捗付きの `run_operation_with_progress`。自動コミット、別ワークツリーでの実行、Push 中の Pull、競合後の続行を調整し、内部の `apply_action` が個々の操作を振り分ける。GitHub に新規リポジトリを作った直後の Push には、単発で upstream を設定する `publish_branch` を使う。

Git CLI など別プロセスからの変更もあり得るため、コミットや作業ファイルを更新する操作では、実行前に対象と予定した状態を照合する。IPC の項目を追加・変更するときは、TypeScript の型と Rust の Serde 属性を照合する。

履歴と差分は画面に必要な範囲だけを描画し、グラフのレーン配置と差分モデルの計算には Web Worker を使う。性能の再測定方法は [README の性能測定](../README.md#性能測定) を参照。

Git 実行層とリポジトリ単位の状態管理の設計は GitHub Desktop を参照した。[Git 実行層](https://github.com/desktop/desktop/blob/development/app/src/lib/git/core.ts)・[リポジトリ状態管理](https://github.com/desktop/desktop/blob/development/app/src/lib/stores/git-store.ts)

## 変更の確認

- Git 操作だけを確認するなら `cargo test --locked -p gitrin-core` を使う。[core/tests/git_workflows.rs](../core/tests/git_workflows.rs) は一時リポジトリ、bare remote、linked worktree を使って実際の Git 操作を検証する。
- 表示用のデータ処理だけを確認するなら `npm test` を使う。`src/lib/` の各機能の近くに差分、グラフ、ファイル一覧などのテストがある。
- デスクトップで確認するときは作業用の Git リポジトリを開く。変更箇所に応じて、部分ステージとコミット、競合の採用と続行、History と Graph の表示、別ウィンドウへの更新反映を確認する。機能別の確認条件は [AGENTS.md](../AGENTS.md) にある。

## 配布用ビルド

macOS で `npm run build:qa` を実行すると、ローカル確認用のアドホック署名済みアプリが `target/release/bundle/macos/Gitrin.app` に生成される。Finder で表示するには `open -R target/release/bundle/macos/Gitrin.app` を実行する。

Windows x64 では `npm run tauri build -- --bundles nsis` で `target/release/bundle/nsis/` にインストーラーを生成する。macOS からクロスビルドするときは `cargo-xwin` と NSIS を使う。[Tauri の Windows ビルド手順](https://v2.tauri.app/distribute/windows-installer/#build-windows-apps-on-linux-and-macos)
