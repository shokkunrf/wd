# CLAUDE.md

`wd`プロジェクトの開発ガイドライン。

## プロジェクト概要

wdはworkspaceとinstanceを扱うCLIで、Rustで書く。配るのは1つの実行ファイルで、ホストのコマンド、コンテナのコマンド、発行サービスをサブコマンドで切り替える。仕様の正本は`docs/design/workspace-spec.md`と`docs/design/instance-spec.md`で、決定はshokkunrf/autopilot-sandboxの`docs/adr/`にある。実行ファイルのcrateは`app/`にあり、Rustの規約とコマンドは`app/CLAUDE.md`に書く。

## commitの規約

- commitの前に、サブエージェントによるレビューを必ず行う
- commitの前に、整形とlintとテストを走らせる
- commitメッセージは1行で、何のために何をしたかを書く。トレーラーは書かない。2行以上が要るcommitは、レビューするには大きすぎるので分ける。squashマージのcommitは、本文に各commitのメッセージや、GitHubが足すトレーラーが並んでよい
- PRのcommitは、作った過程の記録ではなく、レビューしやすい大きさの責務ごとに分ける。マージはsquashなので、PRのcommitはレビューのためにある
- フォーマッタがPRと関係のない行を変えるときは、整形だけを別のPRにして先に出す。squashマージでは、同じPRの中でcommitを分けても1つになるためである
- PRはdraftで作る。readyにするのは人である
- まだpushしていないcommitへの修正は、pushする前にローカルでそのcommitに入れて組み直す
- push済みのcommitを直すときは、draftの間なら組み直してforce pushする。readyの後の修正は、レビュアーが差分を確かめやすい粒度のcommitとして足し、force pushはしない。`develop`の変更は、draftの間ならrebaseで、readyの後ならmergeで取り込む
- 組み直すときは、直すものを先にローカルで修正のcommitとして足し、そのHEADのSHAを控えてから組み直す。組み直しでは中身を変えず、控えたSHAとの`git diff`が空であることを確かめる。`develop`へのrebaseは組み直しと分け、組み直しを確かめてから行う
- force pushは、`gh pr view <PR> --json headRefOid`でリモートのSHAを取り、そのSHAが、組み直しやrebaseを始める前に控えたSHAの履歴に含まれることを確かめてから、`--force-with-lease`に渡して行う。rebaseだけのときも、始める前にHEADのSHAを控える
- 試しに作ったファイルやコアダンプをcommitに入れない

## 言語

- エラーなどの出力と、コード（Rust、shell、workflowのstepの名前、TOMLやDockerfileのコメント）は英語で書く。コードの中で日本語を使わない
- commitメッセージとPRの題は英語で書く。PRの題は、squashマージのcommitの題になるため
- PRの本文、Issue、CLAUDE.mdは日本語で書く

## コメント

- コードのコメントと文字列に、Issue、PR、ADRの番号のようなアプリの外のことを書かない
- コメントは1行にし、コードから読み取れない理由や保証だけを書く。コードの言い直しは書かない。`# shellcheck disable=...`のようなlintへの指示は、コメントに数えない。`service/`のshellは、wd#24で置き換えるまで今のままにする
- テストにはテストごとのコメントを付けず、何を確かめるかはテストの名前に書く。入力の理由が名前と入力から分からないときだけ、コメントを書く

## workflowの書き方

botが書いたworkflowはマージの前のブランチでも動くので、影響の及ぶ範囲を狭める。

- workflowの先頭に`permissions: {}`を書き、jobごとに最小の`permissions`を書く
- `uses:`のactionはタグで書き、commitは`.github/workflows/actions.lock`で固定する。使うactionはshokkunrf/wdのGitHub Actionsの許可リストに入れ、追加はcrateと同じく人が承認する
- workflowはリポのsecretを使わない
- workflowを変えたら、`gh actions-lock`で`actions.lock`を作り直し、同じcommitに含める。`verify-lockfile.yml`が`gh actions-lock --verify`で照合する

## リリース

Releaseは人がGitHubのActionsタブから作る。`app/Cargo.toml`の`version`を上げるPRを`develop`にマージし、`Release`のworkflowを、ブランチ（通常は`develop`）を選んで手で走らせる。botとセッションは、workflowを走らせず、Releaseもタグも作らない。

`version`を上げるPRでは、`README.md`、`docs/README.ja.md`、`docs/runbook.md`が指すタグとバージョンも揃える。

workflowは`app/Cargo.toml`のバージョンから`v<バージョン>`を決め、そのタグか、`v<バージョン>`という名前のRelease（draftを含む）が既にあれば止まる。muslで静的リンクした実行ファイルを作り、`wd-linux-x86_64.tar.gz`、`SHA256SUMS`、バージョンを埋め込んだ`install.sh`を、ビルドしたcommitを対象にしたdraftのpre-releaseとして作る。tar.gzの最上位のディレクトリは`wd-linux-x86_64/`である。タグはdraftを公開したときに作られる。人はdraftの中身を確かめて公開する。draftが誤っていれば、draftを消してworkflowをもう一度走らせる。

Releaseは公開するとファイルとタグが変更不能になる。リポの設定で変更不能なReleaseを有効にしておく。公開した後に誤りが見つかれば、タグを動かさず、`app/Cargo.toml`のバージョンを上げて次のバージョンで出す。pre-releaseのバージョン（`0.5.0-rc.1`）も同じで、同じタグを出し直さず、識別子を変えて出す。

wd#25でホストをRustのwdに切り替えるまでは、pre-releaseとして出す。pre-releaseでないReleaseは`latest`になり、shellのwdの`wd update`は、`latest`のReleaseの`install.sh`からwdをインストールするためである。コンテナにwdを入れる共用のfeatureは、別のリポにあり、`releases/download/<タグ>/install.sh`を`--container`付きで実行する。wdのリポはfeatureもレジストリのパッケージも公開しない。

## コマンド

```sh
prettier --write "**/*.md"                                                                                                                                           # Markdownの整形。本家の原文は`.prettierignore`で外す
gh extension install github/gh-actions-lock --pin v0.4.0                                                                                                             # gh-actions-lockのインストール
gh actions-lock                                                                                                                                                      # `actions.lock`の作り直し
shellcheck install.sh service/install service/wd-token-issuer scripts/package-release.sh scripts/test-install.sh scripts/update-vendored-skills.sh                   # shellのlint。CIと同じ
shfmt -d -ln posix -i 2 -bn install.sh service/install service/wd-token-issuer scripts/package-release.sh scripts/test-install.sh scripts/update-vendored-skills.sh  # shellの整形の検査。CIと同じ
scripts/update-vendored-skills.sh                                                                                                                                    # 同梱した本家のスキル原文とライセンスを、上流のmainの先頭から取り直す
```

CIのshellcheckとshfmtは、開発コンテナのDebian trixieのaptと同じバージョン（0.10.0と3.8.0）にする。shokkunrf/autopilot-sandboxの`workspaces/autopilot/.devcontainer/Dockerfile`も、同じくDebian trixieのaptでインストールする。

## ファイル構成

- `app/` — 実行ファイルのcrate
- `service/` — shellの発行サービス。wd#24で置き換えるまで使う
- `install.sh` — Releaseのインストーラ。引数が無ければホストに`wd`だけを入れ、`--container`ならコンテナの`/usr/local/wd/`に、実行ファイルと`gh`と`hooks/pre-push`のshimとライセンスの表示を、入れ替えで置く。shimは判定を持たず`/usr/local/wd/wd internal <動詞>`に`exec`で渡すだけで、`install.sh`が書く。Releaseにアップロードするときにバージョンを埋め込む
- `skills/` — `internal open`がinstanceの`.claude/skills/`に書くスキル。実行ファイルに`include_str!`で入れ、一覧は`app/src/commands/internal/open/claude.rs`にある。ファイルを足したら一覧にも足し、テストが一覧と中身を比べる。`skills/grill/upstream-*`は本家mattpocock/skillsの原文とライセンスで、`scripts/update-vendored-skills.sh`が書く
- `scripts/package-release.sh` — `wd-linux-x86_64.tar.gz`と`SHA256SUMS`とバージョンを埋め込んだ`install.sh`を作るスクリプト。リリースのworkflowとCIが同じものを使う
- `scripts/test-install.sh` — CIがコンテナの中で走らせる、`install.sh`のホストとコンテナのインストールの試験。偽のcurlとwgetで、`package-release.sh`が作ったファイルを取らせる
- `scripts/update-vendored-skills.sh` — `skills/grill/upstream-*`を本家のmainの先頭のcommitから取り直すスクリプト
- `README.md`、`docs/README.ja.md` — 英語と日本語の紹介。wdの説明、インストール、コマンドの一覧、使い始めの手順、v1のREADMEへの案内を書き、ホストの要件と手順と仕様は`docs/`の文書へ案内する
- `docs/runbook.md` — ホストの準備と運用の手順。人がホストで行うことを、`README.md`が指すバージョンの動きに沿って書く
- `docs/design/` — workspace仕様とinstance仕様。仕様の正本
- `.devcontainer/` — 開発コンテナ。Rustのtoolchainは`rust` featureで、musl-tools、shellcheck、shfmt、cargo-denyはDockerfileでインストールする
- `.github/workflows/` — CIとリリースと、使うactionのcommitを固定する`actions.lock`
