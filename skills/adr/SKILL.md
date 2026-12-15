---
name: adr
description: 議論の結論をADRとしてcontrolリポジトリに記録し、レビュー用PRを作成する。議論が決着したとき、決定を永続化するために使う。
disable-model-invocation: true
---

# 結論をADRに記録する

議論の結論をcontrolリポのADRとして書き、PRを作成する。**このPRの承認=意思決定のゲート**なので、マージは絶対に自動で行わずユーザーに委ねる。

## 前提の解決

1. controlリポのcheckoutを特定する: `internal up`が置いたworkspace.yamlのコピー`../../.wd/workspace.yaml`の`control:`がリポ名を示し、checkoutは`repos/<リポ名>/`にある。解決できなければユーザーに確認する。fetchと一時的なworktreeの作成はこのcheckoutの中で行う。規約を読み、ADRを書き、pushし、PRを作るのは、「手順」の2で作る一時的なworktreeの中である。
2. 引数がADRの題名。なければ議論内容から提案してユーザーに確認する。
3. instanceに`NOTES.md`があれば読み、関連するメモをContextに反映する。

## ADRの書き方

ADRの規約とテンプレートは、workspaceが決め、controlの`docs/adr/README.md`に置く。読むのは、controlの`origin/HEAD`が指す、originの既定ブランチから作る一時的なworktreeのものである。instanceの作業ブランチのものは古いことがある。番号の決め方、テンプレート、同じPRで既存のADRに書き足すことは、この規約に従う。ADRの置き場所は`docs/adr/NNNN-<slug>.md`である。

## 手順

1. `git fetch origin`する。
2. controlのcheckoutで、ADR用の一時的なworktreeを、ローカルのブランチを作らずに作る: `d="$(mktemp -d)" && git worktree add --detach "$d" origin/HEAD && echo "$d"`。表示されたパスを控え、手順3〜6で使う。instanceの作業ブランチのworktreeは切り替えない。このworktreeはinstanceのCLAUDE.mdが定める書いてよい場所の例外で、ADRを書くためだけに使う。ローカルのブランチを作らないのは、PRのマージの後にリモートのブランチが消えたとき、bareに残ったブランチのcommitが未pushとして報告され続けないためである。
3. 一時的なworktreeの`docs/adr/README.md`を読み、その規約で番号NNNNを決める。READMEが無ければ、手順6で片付け、書かずにユーザーに確認する。
4. 一時的なworktreeで、ADRファイルと、規約が同じPRで変えると定める既存のADRを書いてcommitし、`git push origin HEAD:refs/heads/adr/NNNN-<slug>`でpushする。
5. PR bodyは一時的なworktreeの外の一時ファイルに書き、一時的なworktreeの中で`gh pr create --head adr/NNNN-<slug> --title "ADR NNNN: <題名>" --body-file <一時ファイル>`で作成する。bodyにはDecisionの要約と、この決定で閉じられるcontrolリポのIssueがあれば`closes #N`を書く。
6. 途中で失敗したときも含めて、`git worktree remove <控えたパス>`で片付ける。片付けられなければ、残ったパスと`git worktree remove --force <パス>`のコマンド行を報告する。残ったworktreeは、同じ名前でのやり直しと、そのリポのbareの片付けを妨げる。PRができていればURLを報告して終了する。**マージはしない。**
