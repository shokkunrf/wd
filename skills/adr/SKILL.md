---
name: adr
description: 議論の結論をADRとしてcontrolリポジトリに記録し、レビュー用PRを作成する。議論が決着したとき、決定を永続化するために使う。
disable-model-invocation: true
---

# 結論をADRに記録する

議論の結論をcontrolリポのADRとして書き、PRを作成する。**このPRの承認=意思決定のゲート**なので、マージは絶対に自動で行わずユーザーに委ねる。

## controlリポ

controlリポのcheckoutは、instanceの`repos/<control>/`にある。`<control>`は、`../../.wd/workspace.yaml`の`control:`の値である。`control:`の値かcheckoutが見つからなければ、ユーザーに確認する。

ADR、ADRの規約、topicのテンプレートは、作業ブランチではなく既定ブランチから読む。作業ブランチのものは古いことがあるからである。`git -C repos/<control> fetch origin`してから、`git -C repos/<control> show origin/HEAD:<パス>`で読む。

ghでは、操作するリポを`-R <org/repo>`で指定する。どのリポでも、`org/repo`は`git -C repos/<リポ名> remote get-url origin`が返すURLから取り出す。

## 準備

1. 「controlリポ」の節に従って、controlリポを見つけ、`org/repo`を取り出す。
2. 引数がADRの題名。なければ議論内容から提案してユーザーに確認する。
3. instanceに`NOTES.md`があれば読み、関連するメモをContextに反映する。

## ADRの規約

ADRの規約とテンプレートは、controlリポの`docs/adr/README.md`にある。番号の付け方と書き方、同じPRで直す既存のADRは、この規約が定める。規約は手順3で読む。

## 手順

1. `git -C repos/<control> fetch origin`する。
2. ADR用の一時的なworktreeを追加する: `d="$(mktemp -d)" && git -C repos/<control> worktree add --detach "$d" origin/HEAD && echo "$d"`。表示されたパスを`<worktree>`として控え、手順3〜6で使う。ローカルのブランチは作らない。作ると、PRをマージしてリモートのブランチが消えた後も、bareに残ったそのブランチのcommitが未pushとして報告され続ける。instanceの作業ブランチのworktreeは切り替えない。instanceのCLAUDE.mdは、書いてよい場所を定め、bareには触れないとしている。このworktreeの追加と削除はその例外で、ADRを書くためだけに行う。
3. `<worktree>/docs/adr/README.md`を読み、規約に従って番号NNNNを決める。openなPRにあるADRも数えるよう規約が定めていれば、`gh pr list -R <org/repo>`で調べる。READMEが無いか、番号の付け方が書かれていなければ、ADRは書かない。手順6のとおりworktreeを片付けてから、READMEを既定ブランチに置くPRが必要なことを伝え、どうするかユーザーに確認する。
4. `<worktree>/docs/adr/NNNN-<slug>.md`にADRを書く。旧ADRを置き換えるときや元ADRを改正するときのように、規約が同じPRでの修正を求めるADRがあれば、それも直す。`git -C <worktree> add docs/adr`と`git -C <worktree> commit`でcommitし、`git -C <worktree> push origin HEAD:refs/heads/adr/NNNN-<slug>`でpushする。
5. PRの本文には、Decisionの要約を書く。この決定で閉じるcontrolリポのIssueがあれば、`closes #N`も書く。本文は一時ファイルに書き、`<worktree>`の中には置かない。`gh pr create -R <org/repo> --head adr/NNNN-<slug> --title "ADR NNNN: <題名>" --body-file <一時ファイル>`でPRを作る。
6. worktreeを片付ける。commitしてまだpushできていなければ、消すと書いたADRが失われるので、worktreeは消さずにパスを報告する。それ以外は、途中で失敗したときも含めて、`git -C repos/<control> worktree remove <worktree>`で消す。消せなければ、残ったパスと、`git -C repos/<control> worktree remove --force <worktree>`のコマンドを報告する。worktreeが残っていると、controlリポのbareを片付けられない。PRができていればURLを報告して終了する。**マージはしない。**
