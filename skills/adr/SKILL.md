---
name: adr
description: 議論の結論をADRとしてcontrolリポジトリに記録し、レビュー用PRを作成する。議論が決着したとき、決定を永続化するために使う。
disable-model-invocation: true
---

# 結論をADRに記録する

議論の結論をcontrolリポのADRとして書き、PRを作成する。**このPRの承認=意思決定のゲート**なので、マージは絶対に自動で行わずユーザーに委ねる。

## 前提の解決

1. controlリポのcheckoutを特定する: `internal up`が置いたworkspace.yamlのコピー`../../.wd/workspace.yaml`の`control:`がリポ名を示し、checkoutは`repos/<リポ名>/`にある。解決できなければユーザーに確認する。番号を決めるまでのgit・gh操作はこのcheckoutの中で行う。ADRを書き、pushし、PRを作るのは、「手順」の2で作る一時的なworktreeの中である。
2. 引数がADRの題名。なければ議論内容から提案してユーザーに確認する。
3. instanceに`NOTES.md`があれば読み、関連するメモをContextに反映する。

## ADRの書き方

置き場所は`docs/adr/NNNN-<slug>.md`。形式はMADR準拠:

```markdown
---
date: <今日の日付>
---

# NNNN: <題名>

## Context and Problem Statement

何が問題だったか。前提と制約。

## Decision Drivers

判断を左右した要因。

## Considered Options

検討した選択肢を1行ずつ列挙。

## Decision Outcome

選んだ選択肢と、その理由。断定形で書く。

### Consequences

- Good: この決定で得るもの
- Bad: 失うもの・今後従う必要のある規約
```

- 長さは1〜2画面。会話の再掲ではなく決定の記録として書く。数ヶ月後の自分が3分で「なぜ」を思い出せることが基準。
- ADRは「何が起きるか」の高度で書く。コマンド名・フラグ名・キー名・パスなどのツール実装語は書かない。ファイル名は書いてよい。gitやcomposeのような外部ツールの語は書いてよい。外部ツールが定めたコマンドやキーの名前も書いてよい。
- 実装を別の言語で書き直しても正しいままの文を書く。名前を変えるだけで書き直しになる文は書かない。書いてよいと定めたファイル名と外部ツールの語は、名前であっても書いてよい。その具体を変えると決定の理由が崩れるときは、具体でも書く。
- コマンド・フラグ・キー・パスは、ADRではなく、そのworkspaceで細部を持つ仕様書・設計文書・コードに書く。
- 既存のADRを引用するときは、引用元の今の文字と一字一句合わせる。表記整理で既存のADRの文を変えるときは、その文を引用している他のADRも同じPRで合わせる。
- 決めたことだけを書く。未決の事項・将来の予定・暫定の注記(「後で改める」「拡張の土台」「成熟したら」)は書かない。未決はtopic、予定はtaskが追う。Consequencesも決定の帰結に限り、将来の可能性は書かない。
- **1本1決定**: 単独で覆せる決定ごとにADRを分け、複数の決定を束ねない(束ねると一部の改正で全文の複製か改正ADRが要る)。題名が複数の独立した決定を含むなら、分けて別々に起票する。
- 一覧は`docs/adr/`のファイルそのもの(目次は持たない — ファイルの存在から導出できる情報を二重管理しない)。
- 番号は起案順(デフォルトブランチとopen PRにあるADRの最大番号+1)であり、マージ順とは独立。欠番は却下または撤回された提案の痕跡で、closeされたPRから辿れる。
- statusはファイルに持たない。デフォルトブランチにあるADRは有効(accepted)、open PRにあるものはproposed。
- 決定を置き換えるときは新しいADRを書き、同じPRで旧ADRのfrontmatterに`superseded-by: NNNN`を追記する。置き換える側のADRのfrontmatterには`supersedes: MMMM`を書く。複数の決定を束ねた既存ADRの一部だけを改める場合に限り、差分だけを書いた改正ADR(frontmatterに`amends: MMMM`)を新設し、同じPRで元ADRに`amended-by: NNNN`を追記する(元ADRは改正部分を除き有効のまま。1本1決定に従うADRでは発生しない)。改正ADRが置き換えられたときは、同じPRで元ADRの`amended-by`にあるその番号を、置き換えたADRの番号に差し替える。
- マージ済みADRの決定内容は編集しない。決定に触れない表記整理(誤字・整形・記載高度の是正・参照の更新・未決や予定の記述の除去)は通常の小PRで行い、PR本文で決定に触れないことを宣言し、レビューで決定の不変を確認する。
- 整形規則: 文章の途中で改行しない。アルファベット・数字と日本語の間にスペースを入れない。丸括弧の注釈は最小限にする。

## 手順

1. `git fetch origin`し、番号NNNNを決める。fetch後のorigin既定ブランチ上の`docs/adr/`とopen中のADR PRの両方を見て最大+1。4桁ゼロ埋め、初回は0001。
2. controlのcheckoutで、ADR用の一時的なworktreeを、ローカルのブランチを作らずに作る: `d="$(mktemp -d)" && git worktree add --detach "$d" origin/<既定ブランチ> && echo "$d"`。表示されたパスを控え、手順3〜5で使う。instanceの作業ブランチのworktreeは切り替えない。このworktreeはinstanceのCLAUDE.mdが定める書いてよい場所の例外で、ADRを書くためだけに使う。ローカルのブランチを作らないのは、PRのマージの後にリモートのブランチが消えたとき、bareに残ったブランチのcommitが未pushとして報告され続けないためである。
3. 一時的なworktreeでADRファイルを書いてcommitし、`git push origin HEAD:refs/heads/adr/NNNN-<slug>`でpushする。
4. PR bodyは一時的なworktreeの外の一時ファイルに書き、一時的なworktreeの中で`gh pr create --head adr/NNNN-<slug> --title "ADR NNNN: <題名>" --body-file <一時ファイル>`で作成する。bodyにはDecisionの要約と、この決定で閉じられるcontrolリポのIssueがあれば`closes #N`を書く。
5. 途中で失敗したときも含めて、`git worktree remove <控えたパス>`で片付ける。片付けられなければ、残ったパスと`git worktree remove --force <パス>`のコマンド行を報告する。残ったworktreeは、同じ名前でのやり直しと、そのリポのbareの片付けを妨げる。PRができていればURLを報告して終了する。**マージはしない。**
