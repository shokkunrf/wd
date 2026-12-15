# CLAUDE.md

`wd`プロジェクトの開発ガイドライン。

## プロジェクト概要

git worktree manager with devcontainer support。単一のPOSIX shスクリプト。

## 開発ルール

- **POSIX sh互換** — `#!/bin/sh`で動作すること。`local`, 配列, `[[ ]]`, `pipefail`等のbash拡張は禁止
- **単一ファイル** — `wd`ファイルに全コマンドを実装。ビルドステップなし
- **セクション順序** — utils → cmd_clone → cmd_list → cmd_add → cmd_remove → usage → main
- **変数名** — グローバル変数汚染を避けるため`_`接頭辞を使用し、関数末尾で`unset`する

## コマンド

```sh
shfmt -d -ln posix -i 2 -bn $(find . -name '*.sh')  # shfmtによるフォーマットチェック
shellcheck -s sh $(find . -name '*.sh')  # ShellCheckによるlint
sh tests/test_unit.sh && sh tests/test_integration.sh  # テスト実行
sh src/wd.sh --version              # 動作確認
dash src/wd.sh --version            # POSIX互換確認
prettier --write "**/*.md"          # Markdownフォーマット
```

## ファイル構成

- `src/wd.sh` — 本体（インストール時に`wd`としてコピー）
- `docs/design.md` — 技術設計書
- `install.sh` — インストーラ
- `.github/workflows/` — CI/CDワークフロー

## ブランチとリリース

このブランチ`v1`は、wd 1を保守するためにある。`develop`はwd 2なので、wd 1の変更は`v1`へのPRにする。

Releaseは人がGitHubのActionsタブから作る。`Release`のworkflowを、ブランチ`v1`を選び、`v1.2.1`のようなタグを入れて走らせる。workflowは、テストを走らせ、`wd`と`install.sh`にタグを埋め込み、`wd`、`install.sh`、`wd.sha256`を、走らせたcommitを対象にしたdraftのReleaseに置く。タグはdraftを公開したときに作られる。botとセッションは、workflowを走らせず、Releaseもタグも作らない。

`wd update`は`latest`を見ず、pre-releaseを除いたwd 1のうち最新のReleaseの`install.sh`を実行する。Releaseの`install.sh`は、埋め込まれたタグのwdを入れる。

wd 2のReleaseが`latest`になった後は、wd 1を`latest`にしない。workflowはそのとき、draftを`latest`にしない設定で作る。公開の画面でも「Set as the latest release」を外す。

READMEのインストールのコマンドは、出すタグを指す。リリースの前のPRで直す。

workflowを変えたら、`gh actions-lock`で`.github/workflows/actions.lock`を作り直し、同じcommitに含める。`verify-lockfile.yml`が照合する。
