# wd

[English](../README.md)

このREADMEはwd 2の説明である。git worktreeを扱うshellのスクリプトだったwd 1の説明は、[v1.2.0のREADME](https://github.com/shokkunrf/wd/blob/v1.2.0/docs/README.ja.md)にある。

wdは、workspaceの開発コンテナを起動し、その中でinstanceを開く。workspaceは、controlのリポの`workspace.yaml`が定めるリポの組である。instanceは目的ごとの作業場で、workspaceの各リポのgit worktreeと、スマホやブラウザからつながるClaude Codeのセッションを持つ。

wdは、静的リンクしたLinux x86_64向けの実行ファイル1つで動く。コンテナの中のgitと`gh`は、ホストのサービスが発行するGitHub Appのトークンで、pushとPRの作成を行う。

## インストール

```sh
curl -fsSL https://github.com/shokkunrf/wd/releases/download/v2.0.0/install.sh | sh
```

`/usr/local/bin`以外に入れるときは、そのディレクトリを作り、`curl … | WD_INSTALL_DIR=<dir> sh`と打つ。wdのほかにホストに要るものは、[runbook](runbook.md)にある。

## 使い方

```
wd init --root <dir>                     rootを作り、名義台帳の雛形を書く
wd validate [<file>]                     workspace.yamlを検査する
wd up <URL> --identity <key> [--name <name>]
                                         controlのリポのworkspaceを起動する
wd up <name> [--identity <key>]          既にあるworkspaceを、呼び名で起動する
wd down <name> [--force]                 workspaceのコンテナとネットワークを消す
wd open <name> <instance>                instanceを開き(無ければ作り)、Claude Codeのセッションを始める
```

`<name>`はworkspaceの呼び名で、runbookの`<呼び名>`にあたる。

最初の`wd up`の前に、`wd init`を打ち、発行サービスを入れ、GitHub Appを作り、名義台帳を書く。`wd up`の後、`wd open`の前に、コンテナの中のClaude Codeにログインする。手順は[runbook](runbook.md)にある。

## 文書

- [runbook](runbook.md): ホストの準備と運用の手順
- [workspace仕様](design/workspace-spec.md): workspaceとコマンドの仕様
- [instance仕様](design/instance-spec.md): instanceの仕様

## ライセンス

MIT
