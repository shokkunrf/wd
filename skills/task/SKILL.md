---
name: task
description: 議論から生まれた作業を対象リポジトリのIssueとして起票する。
disable-model-invocation: true
---

# タスクをIssueに起票する

議論で決まった作業単位を、対象リポジトリのGitHub Issueにする。

## 方針

- Issueは薄い作業伝票。本文は「何をするか・受け入れ条件・根拠リンク」だけにする。
- 設計の理由は書かない。それはADRの仕事で、Issueは閉じたら埋もれる。

## 引数

`<repo> <題名>`の形式。repoは`repos/`配下のcheckout名か`org/repo`。引数がなければ会話の文脈からタスク案を列挙してユーザーに確認する。

## 手順

1. 対象リポの`org/repo`を`git -C repos/<repo> remote get-url origin`から解決する。
2. 根拠リンクを確認する: 直前に/adrで作ったPRか既存ADR、なければgrillの整理を反映したIssue等。決定に基づかない単純作業なら省略可。不明ならユーザーに確認する。
3. 本文を組み立てる:

```markdown
## やること

2〜5行の自己完結した指示。

## 受け入れ条件

検証可能な条件を1〜3個。grillの受け入れ条件があればそのまま使う。

## QA観点

任意。grillのQA観点から転記する。verify・E2Eで見るべきこと。

## 根拠

ADRのURL。なければgrill整理済みIssue等。単純作業なら省略可。
```

4. `gh issue create -R org/repo --title "<題名>" --body-file <一時ファイル>`で起票する。リポに適切な既存ラベルがあれば`--label`を付ける。
5. 起票したURLを一覧で報告する。
