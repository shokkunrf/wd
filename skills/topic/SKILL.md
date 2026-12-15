---
name: topic
description: 未決の論点・次に議論すべき事項をcontrolリポジトリのIssueに起票する。
disable-model-invocation: true
---

# 未決の論点を記録する

議論で「今は決めない」と判断した論点や、議論中に見つかった新しい検討事項を、controlリポのIssueとして横断バックログに積む。次回の議論の種になる。

## 引数

論点の題名。なければ会話の文脈から未決事項を列挙してユーザーに確認する。

## controlリポ

controlリポのcheckoutは、instanceの`repos/<control>/`にある。`<control>`は、`../../.wd/workspace.yaml`の`control:`の値である。`control:`の値かcheckoutが見つからなければ、ユーザーに確認する。

controlリポのファイルは、作業ブランチではなく既定ブランチから読む。作業ブランチのファイルは古いことがあるからである。`git -C repos/<control> fetch origin`してから、`git -C repos/<control> show origin/HEAD:<パス>`で読む。

ghでは、操作するリポを`-R <org/repo>`で指定する。`org/repo`は、`git -C repos/<リポ名> remote get-url origin`が返すURLから取り出す。

## Issueのテンプレート

本文のテンプレートとIssueに付けるラベルは、controlリポの`.github/ISSUE_TEMPLATE/topic.md`にある。人がGitHubの画面から起票するときも、同じテンプレートが使われる。

## 手順

1. 「controlリポ」の節に従って、controlリポを見つけ、`org/repo`を取り出す。
2. テンプレートを既定ブランチから読む。読めなければ起票しない。読めなかった理由、controlリポの既定ブランチにテンプレートを置くPRが必要なこと、論点の題名と内容を、ユーザーに伝える。
3. テンプレートの先頭で`---`に囲まれた部分を、front matterという。その`labels`の値が、Issueに付けるラベルである。文字列ならカンマで分け、前後の空白を除く。配列なら各要素を使う。`labels`が無いか空なら、ラベルは付けない。
4. front matterの後が本文のひな形である。各節の`<!-- -->`にある指示に従って本文を埋め、指示のコメントを消してから、一時ファイルに保存する。
5. ラベルごとに`gh label create <ラベル> -R <org/repo>`を実行する。「既にある」というエラーは成功として扱う。ほかのエラーで作れなかったラベルは手順6で付けず、そのことを報告する。
6. `gh issue create -R <org/repo> --title "<題名>" --body-file <一時ファイル>`で起票する。ラベルごとに`--label <ラベル>`を付ける。
7. 起票したIssueのURLを報告する。
