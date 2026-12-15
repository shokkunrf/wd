---
name: grill
description: 議論の前段リファインメント。題材についてコードベースが答えられることは調べ、人間の判断が必要な問いだけを残して仕様を精錬する。
disable-model-invocation: true
---

# リファインメント

議論を「調査」と「判断」に分離する。**コードが答えられることはこのスキルが調べ、人間には判断だけを求める。**不明瞭な点がなくなるまでループする。

## 引数

題材: controlリポや各リポのIssue番号かURL、または口頭の課題説明。Issueの場合は`gh issue view -R <org/repo> <番号> --comments`で本文とコメントを読む。

## controlの読み方

controlのcheckoutは`repos/<リポ名>/`にある。リポ名は、`internal up`が置いたworkspace.yamlのコピー`../../.wd/workspace.yaml`の`control:`が示す。解決できなければユーザーに確認する。controlのファイルは、`git -C repos/<リポ名> fetch origin`の後に、`git -C repos/<リポ名> show origin/HEAD:<パス>`で、originの既定ブランチのものを読む。instanceの作業ブランチのものは古いことがある。ADRの一覧は`git -C repos/<リポ名> ls-tree --name-only origin/HEAD docs/adr/`で得る。GitHubのIssueとPRを指す`org/repo`は、各リポの`git -C repos/<リポ名> remote get-url origin`から導く。

## 手順

1. 題材を「目的・背景・現状・期待動作」に要約して提示する。
2. 質問の進め方は本家原文に従う。同ディレクトリの`upstream-grilling.md`をReadしてから始める。事実は人に聞かずに調べる。調べる先は、instanceの`repos/`の各リポと、過去の決定があるcontrolの`docs/adr/`である。調べるのをサブエージェントに任せるときは、controlの読み方の節の読み方を指示に含める。観点の例: 関係する画面・エンドポイント・APIスキーマ、権限・feature flag・設定値、既存テストとQAの当たり所、類似実装。
3. 問いの形について原文に足す規則は1つだけ: 選択肢のある問いは選択肢に番号を付け、推奨を`Q1=2`のように問いと選択肢の番号で示す。スマホから`Q1=2`の形だけで答えられるようにするためである。
4. frontierが空になったら、結果を次の形に整理して提示する:
   - **共通認識** — 確認済みの事実
   - **合意した仕様**
   - **受け入れ条件** — 検証可能な形で、作業単位ごとに1〜3個に収まる粒度。後で/taskの受け入れ条件欄にそのまま使う
   - **QA観点** — verify・E2Eで見るべきこと
   - **未決事項** — /topic候補
5. ユーザー確認後、題材がIssueならこの整理を`gh issue comment`で反映する。コメント冒頭に「この整理は暫定。決着はADR PRの承認」と明記する。決定の正本はADRであり、Issueコメントを決定の記録にしない。

## ゴールと境界

- ゴールは「実装方法まで含めた認識がその場で揃う」状態。**実装はこのスキルでは行わない。**
- この後の流れ: **通常はこのセッションのまま**`.claude/skills/conclude/SKILL.md`をReadし、その手順へ接続して締めまで行う。セッションを分けるのは発散的な設計議論が必要な場合のみ。
