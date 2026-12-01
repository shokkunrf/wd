# CLAUDE.md

`wd`プロジェクトの開発ガイドライン。

## プロジェクト概要

wdはworkspaceとinstanceを扱うCLIで、Rustで書く。配るのは1つの実行ファイルで、ホストのコマンド、コンテナのコマンド、発行サービスをサブコマンドで切り替える。仕様の正本はshokkunrf/autopilot-sandboxの`docs/design/workspace-spec.md`と`docs/design/instance-spec.md`で、決定はそこの`docs/adr/`にある。実行ファイルのcrateは`app/`にあり、Rustの規約とコマンドは`app/CLAUDE.md`に書く。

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

Releaseは人がGitHubで、`develop`のcommitから作る。botとセッションは、Releaseもタグも作らない。タグは`v<app/Cargo.tomlのバージョン>`にし、その前に`app/Cargo.toml`の`version`を上げるPRをマージしておく。

Releaseを公開すると`.github/workflows/release.yml`が走り、muslで静的リンクした実行ファイルを作って、`wd-<バージョン>-x86_64-unknown-linux-musl.tar.gz`、`SHA256SUMS`、バージョンを埋め込んだ`install.sh`をそのReleaseにアップロードする。タグと`app/Cargo.toml`のバージョンが違えば止まる。

wd#25でホストをRustのwdに切り替えるまでは、pre-releaseとして出す。pre-releaseでないReleaseは`latest`になり、shellのwdの`wd update`と、`ghcr.io/shokkunrf/devcontainer-features/wd`のfeatureの既定は、`latest`のReleaseからwdをインストールするためである。`install.sh`をReleaseにアップロードするのは、これらが`releases/latest/download/install.sh`と`releases/download/<タグ>/install.sh`から取得するためである。

Releaseは`feature/assemble.sh`でkitのfeatureも組み立て、devcontainer CLIで`ghcr.io/shokkunrf/wd/wd:<バージョン>`として公開する。公開は別のjob（`feature`）で行う。lockfile無しでnpmから入れるdevcontainer CLIを、`contents: write`の無い、`packages: write`だけのトークンで動かすためである。`feature`のjobは、Releaseにアップロードされたtar.gzを`SHA256SUMS`で確かめてから使うので、featureの実行ファイルはReleaseのものと同じである。公開の直後に`release.yml`が、`ghcr.io/v2/shokkunrf/wd/wd/manifests/<バージョン>`が資格情報なしで200を返すことを確かめ、返さなければ失敗する。Releaseへのアップロードは`feature`のjobの前に済んでいる。そのため`feature`のjobが失敗しても、Releaseには実行ファイルと`install.sh`が既にあり、`feature`のjobが成功するまで、そのReleaseのwdは自分のfeature（`ghcr.io/shokkunrf/wd/wd:<バージョン>`）を取れない。止まったときは、原因を直して`feature`のjobだけを再実行する。featureのバージョンはReleaseのタグから決まるので、pre-releaseのタグ（`v0.5.0-rc.1`）はそのままfeatureのタグ（`0.5.0-rc.1`）になる。

最初の公開のあと、人が一度だけ、ghcr.ioのパッケージ`shokkunrf/wd/wd`を、パッケージの設定でpublicにし、このリポにリンクする。新しいパッケージはprivateで、publicにしないと`devcontainer up`がfeatureを取れず、上の確認で止まるためである。publicにすると取り消せない。確認で止まったときは、publicにしてから`feature`のjobを再実行する。CLIは既にあるバージョンの公開を飛ばすので、再実行は安全である。CLIは公開のたびに、featureの一覧のmetadataを別のパッケージ`ghcr.io/shokkunrf/wd`にも書くので、このリポがそちらにも書き込めることを、パッケージの設定の「Manage Actions access」で確かめる。

## コマンド

```sh
prettier --write "**/*.md"                                                                                                                                                # Markdownの整形
gh extension install github/gh-actions-lock --pin v0.4.0                                                                                                                  # gh-actions-lockのインストール
gh actions-lock                                                                                                                                                           # `actions.lock`の作り直し
shellcheck install.sh service/install service/wd-token-issuer kit/git-credential-wd kit/gh kit/hooks/pre-push feature/assemble.sh feature/wd/install.sh                   # shellのlint。CIと同じ
shfmt -d -ln posix -i 2 -bn install.sh service/install service/wd-token-issuer kit/git-credential-wd kit/gh kit/hooks/pre-push feature/assemble.sh feature/wd/install.sh  # shellの整形の検査。CIと同じ
```

CIのshellcheckとshfmtは、開発コンテナのDebian trixieのaptと同じバージョン（0.10.0と3.8.0）にする。shokkunrf/autopilot-sandboxの`workspaces/autopilot/.devcontainer/Dockerfile`も、同じくDebian trixieのaptでインストールする。

## ファイル構成

- `app/` — 実行ファイルのcrate
- `service/` — shellの発行サービス。wd#24で置き換えるまで使う
- `kit/` — featureが`/usr/local/wd/`に置くshellのファイルと、`templates/`の雛形を持つ。`git-credential-wd`、`gh`、`hooks/pre-push`は、判定を持たず`/usr/local/wd/wd internal <動詞>`に`exec`で渡すだけで、置き場の構成は`/usr/local/wd/`と同じ。`templates/CLAUDE.md`は`internal open`がinstanceのCLAUDE.mdに埋める雛形で、`{{instance}}`、`{{purpose}}`、`{{workspace}}`、`{{control}}`、`{{repos}}`を置き換える。`{{purpose}}`は`templates/CLAUDE.md`にだけ置き、`templates/.claude/`のファイルに置くと`internal open`が止まる
- `feature/` — kitのfeature。`wd/`がfeatureそのもので、`devcontainer-feature.json`の`version`と`install.sh`の`VERSION`はリポでは`0.0.0`と空にしておき、`assemble.sh`がReleaseのバージョンを書き込んで、`kit/`と`skills/`とwdの実行ファイルと著作権表示を`wd/payload/`に集め、実行ビットを付けるファイルの`payload/`からのパスを`payload/executables`に1行ずつ書く。devcontainer CLIが`install.sh`の前にfeatureの全ファイルを0755にするので、`install.sh`はファイルをすべて0644にしてから、`payload/executables`に挙げたものだけを0755にして`/usr/local/wd/`に置く。`..`や絶対パスや`payload/`に無いパスが挙がっていれば止まる
- `install.sh` — Releaseのtar.gzからwdをインストールするスクリプト。Releaseにアップロードするときにバージョンを埋め込む
- `README.md`、`docs/` — shellのwdの説明。wd#30で書き直す
- `.devcontainer/` — 開発コンテナ。Rustのtoolchainは`rust` featureで、musl-tools、shellcheck、shfmt、cargo-denyはDockerfileでインストールする
- `.github/workflows/` — CIとリリースと、使うactionのcommitを固定する`actions.lock`
