---
name: topic
description: 未決の論点・次に議論すべき事項をcontrolリポジトリのIssueに起票する。
disable-model-invocation: true
---

# 未決の論点を記録する

議論で「今は決めない」と判断した論点や、議論中に見つかった新しい検討事項を、controlリポのIssueとして横断バックログに積む。次回の議論の種になる。

## 引数

論点の題名。なければ会話の文脈から未決事項を列挙してユーザーに確認する。

## Issueの書き方

本文のテンプレートと付けるラベルは、workspaceが決め、controlの`.github/ISSUE_TEMPLATE/topic.md`に置く。人がGitHubの画面から起票するときと同じものを使う。読むのは、controlの`origin/HEAD`が指す、originの既定ブランチのものである。instanceの作業ブランチのものは古いことがある。

## 手順

1. controlリポのcheckoutを特定する: `internal up`が置いたworkspace.yamlのコピー`../../.wd/workspace.yaml`の`control:`がリポ名を示し、checkoutは`repos/<リポ名>/`にある。解決できなければユーザーに確認する。`git -C repos/<リポ名> remote get-url origin`から`org/repo`を導出する。
2. `git -C repos/<リポ名> fetch origin`し、`git -C repos/<リポ名> show origin/HEAD:.github/ISSUE_TEMPLATE/topic.md`でテンプレートを読む。読めなければ、起票せず、その理由と、controlの既定ブランチにテンプレートを置くPRが要ることを伝え、論点の題名と本文を報告する。
3. テンプレートの先頭の`---`で囲んだfront matterの`labels`を、付けるラベルとする。文字列ならカンマで分けて前後の空白を除き、配列ならその要素とする。`labels`が無いか空なら、ラベルを付けない。front matterの後ろを本文の形とし、各節の`<!-- -->`の指示に従って書き、指示のコメントは消して、一時ファイルに書く。
4. 各ラベルを`gh label create <ラベル> -R <org/repo>`で作る。既にあるというエラーは、作れたものとみなす。それ以外のエラーで作れなかったラベルは付けずに起票し、そのことを報告する。
5. `gh issue create -R <org/repo> --title "<題名>" --body-file <一時ファイル>`に、ラベルごとに`--label <ラベル>`を足して起票する。
6. 起票したURLを報告する。
