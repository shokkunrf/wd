---
name: conclude
description: 議論セッションの締めの儀式。結論のADR化・各リポへのタスク起票・未決事項の記録を、確認を挟んで一括実行する。
disable-model-invocation: true
---

# 締めの儀式

議論セッションの成果を3つの正規化された出口に流し込む。原則: **状態はgitとGitHubに外部化し、会話は使い捨てる**。

## controlリポ

controlリポのcheckoutは、instanceの`repos/<control>/`にある。`<control>`は、`../../.wd/workspace.yaml`の`control:`の値である。`control:`の値かcheckoutが見つからなければ、ユーザーに確認する。

controlリポのファイルは、作業ブランチではなく既定ブランチから読む。作業ブランチのファイルは古いことがあるからである。`git -C repos/<control> fetch origin`してから、`git -C repos/<control> show origin/HEAD:<パス>`で読む。

ghでは、操作するリポを`-R <org/repo>`で指定する。`org/repo`は、`git -C repos/<リポ名> remote get-url origin`が返すURLから取り出す。

## 手順

### 1. 棚卸し

この会話全体とinstanceの`NOTES.md`を読み、次の3リストを作る。議論が/grillから始まっていた場合は、その整理を棚卸しの一次入力にする:

- **決定事項** — ADRにすべきもの。ADRへの分け方は、controlリポの`docs/adr/README.md`の規約に従う。1つのtopicから複数のADRが出てもよい
- **タスク** — 作業単位ごとに対象リポ・題名・agentに任せるか人間がやるか
- **未決の論点** — 今回決めなかったこと、新しく見つかった検討事項

### 2. 確認

3リストを表で提示し、ユーザーの確認を取る。**確認前に起票・PR作成を始めない。**過剰起票を避ける: 些末なメモはIssueに昇格させずNOTES.mdに残す判断も提示する。

### 3. 実行

確認が取れたものだけ、次の順で実行する。adr・task・topicスキルは自動発動が無効なので、それぞれの`SKILL.md`をReadして手順に従う:

1. 決定事項 → adrスキルの手順でADRを書き、controlリポへPR。マージはしない
2. タスク → taskスキルの手順で各リポにIssue。根拠リンクには1.で作ったADR PRのURLを使い、ADRを作らなかった場合はgrillの題材Issue等を根拠にする。grillのQA観点があれば該当タスクのQA観点欄に転記する
3. 未決の論点 → topicスキルの手順でcontrolリポにIssue
4. **伝播** — 今回の決定が過去の決定・用語・方式を変える場合は、影響するopenなアーティファクトを探して直す。直さずに残した食い違いは、次に読む者を誤らせる。
   - open PR: タイトルと本文にある古い前提や旧用語を、今回の決定に合わせて直す
   - open topic: controlリポの`.github/ISSUE_TEMPLATE/topic.md`の`labels`にあるラベルが付いたopenなIssueである。本文は今の問いを表すように書き換え、どう変わったかはコメントに残す
   - マージ済みのADR: その決定を変えるなら、controlリポの`docs/adr/README.md`の規約に従い、新しいADRで置き換えるか、改正ADRで改める。このADRは棚卸しの決定事項に入れ、確認を経てから1で書く

### 4. 報告

- 作成したADR PR・IssueのURLと、伝播で更新したアーティファクトを一覧で提示する
- grillの題材Issueがあれば、作成したADR PRのURLをそのIssueにコメントで追記する
- `NOTES.md`の消化済みメモに行き先を書き添える
- 最後に「ADR PRの承認がこの議論の決着です」と明示して終了する
