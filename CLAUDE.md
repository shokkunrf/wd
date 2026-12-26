# CLAUDE.md

`wd`プロジェクトの開発ガイドライン。

## プロジェクト概要

wdはworkspaceとinstanceを扱うCLIで、Rustで書く。配るのは1つの実行ファイルで、ホストのコマンド、コンテナのコマンド、発行サービスをサブコマンドで切り替える。仕様の正本は`docs/design/workspace-spec.md`と`docs/design/instance-spec.md`で、決定はshokkunrf/autopilot-sandboxの`docs/adr/`にある。実行ファイルのcrateは`app/`にあり、Rustの規約とコマンドは`app/CLAUDE.md`に書く。

## 規約

- commitメッセージとPRの題は英語で書く。PRの題は、squashマージのcommitの題になるため
- `service/`のshellのコメントは、2行以上のものも、wd#24で置き換えるまで今のままにする
- workflowで使うactionは、shokkunrf/wdのGitHub Actionsの許可リストに入れる。追加はcrateと同じく人が承認する
- `actions.lock`は、`verify-lockfile.yml`が`gh actions-lock --verify`で照合する

## リリース

Releaseは人がGitHubのActionsタブから作る。`app/Cargo.toml`の`version`を上げるPRを`develop`にマージし、`Release`のworkflowを、ブランチ（通常は`develop`）を選んで手で走らせる。

`version`を上げるPRでは、`README.md`、`docs/README.ja.md`、`docs/runbook.md`が指すタグとバージョンも揃える。

workflowは`app/Cargo.toml`のバージョンから`v<バージョン>`を決め、そのタグか、`v<バージョン>`という名前のRelease（draftを含む）が既にあれば止まる。muslで静的リンクした実行ファイルを作り、`wd-linux-x86_64.tar.gz`、`SHA256SUMS`、バージョンを埋め込んだ`install.sh`を、ビルドしたcommitを対象にしたdraftのpre-releaseとして作る。tar.gzの最上位のディレクトリは`wd-linux-x86_64/`である。タグはdraftを公開したときに作られる。人はdraftの中身を確かめて公開する。draftが誤っていれば、draftを消してworkflowをもう一度走らせる。

Releaseは公開するとファイルとタグが変更不能になる。リポの設定で変更不能なReleaseを有効にしておく。公開した後に誤りが見つかれば、`app/Cargo.toml`の`version`を上げて出す。pre-releaseなら、識別子を変える（`2.1.0-rc.1`の次は`2.1.0-rc.2`）。

pre-releaseのバージョンでなければ、人はdraftを公開するときにpre-releaseを外し、`latest`にする。

コンテナにwdを入れる共用のfeatureは、別のリポにあり、`releases/download/<タグ>/install.sh`を`--container`付きで実行する。wdのリポはfeatureもレジストリのパッケージも公開しない。

## コマンド

```sh
prettier --write "**/*.md"                                                                                                                                           # Markdownの整形。本家の原文は`.prettierignore`で外す
gh extension install github/gh-actions-lock --pin v0.4.0                                                                                                             # gh-actions-lockのインストール
gh actions-lock                                                                                                                                                      # `actions.lock`の作り直し
shellcheck install.sh service/install service/wd-token-issuer scripts/package-release.sh scripts/test-install.sh scripts/update-vendored-skills.sh                   # shellのlint。CIと同じ
shfmt -d -ln posix -i 2 -bn install.sh service/install service/wd-token-issuer scripts/package-release.sh scripts/test-install.sh scripts/update-vendored-skills.sh  # shellの整形の検査。CIと同じ
scripts/update-vendored-skills.sh                                                                                                                                    # 同梱した本家のスキル原文とライセンスを、上流のmainの先頭から取り直す
```

CIのshellcheckとshfmtは、開発コンテナのDebian trixieのaptと同じバージョン（0.10.0と3.8.0）にする。

## ファイル構成

- `app/` — 実行ファイルのcrate
- `service/` — shellの発行サービス。wd#24で置き換えるまで使う
- `install.sh` — Releaseのインストーラ。引数が無ければホストに`wd`だけを入れ、`--container`ならコンテナの`/usr/local/wd/`に、実行ファイルと`gh`と`hooks/pre-push`のshimとライセンスの表示を、入れ替えで置く。shimは判定を持たず`/usr/local/wd/wd internal <動詞>`に`exec`で渡すだけで、`install.sh`が書く。Releaseにアップロードするときにバージョンを埋め込む
- `skills/` — `internal open`がinstanceの`.claude/skills/`に書くスキル。実行ファイルに`include_str!`で入れ、一覧は`app/src/instance_files.rs`にある。ファイルを足したら一覧にも足し、テストが一覧と中身を比べる。`skills/grill/upstream-*`は本家mattpocock/skillsの原文とライセンスで、`scripts/update-vendored-skills.sh`が書く
- `scripts/package-release.sh` — `wd-linux-x86_64.tar.gz`と`SHA256SUMS`とバージョンを埋め込んだ`install.sh`を作るスクリプト。リリースのworkflowとCIが同じものを使う
- `scripts/test-install.sh` — CIがコンテナの中で走らせる、`install.sh`のホストとコンテナのインストールの試験。偽のcurlとwgetで、`package-release.sh`が作ったファイルを取らせる
- `scripts/update-vendored-skills.sh` — `skills/grill/upstream-*`を本家のmainの先頭のcommitから取り直すスクリプト
- `README.md`、`docs/README.ja.md` — 英語と日本語の紹介。wdの説明、インストール、コマンドの一覧、使い始めの手順、v1のREADMEへの案内を書き、ホストの要件と手順と仕様は`docs/`の文書へ案内する
- `docs/runbook.md` — ホストの準備と運用の手順。人がホストで行うことを、`README.md`が指すバージョンの動きに沿って書く
- `docs/design/` — workspace仕様とinstance仕様。仕様の正本
- `.devcontainer/` — 開発コンテナ。Rustのtoolchainは`rust` featureで、musl-tools、shellcheck、shfmt、cargo-denyはDockerfileでインストールする
- `.github/workflows/` — CIとリリースと、使うactionのcommitを固定する`actions.lock`
