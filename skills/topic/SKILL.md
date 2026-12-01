---
name: topic
description: 未決の論点・次に議論すべき事項をcontrolリポジトリのIssueに起票する。
disable-model-invocation: true
---

# 未決の論点を記録する

議論で「今は決めない」と判断した論点や、議論中に見つかった新しい検討事項を、controlリポのIssueとして横断バックログに積む。次回の議論の種になる。

## 引数

論点の題名。なければ会話の文脈から未決事項を列挙してユーザーに確認する。

## 手順

1. controlリポのcheckoutを特定する: `internal up`が置いたworkspace.yamlのコピー`../../.wd/workspace.yaml`の`control:`がリポ名を示し、checkoutは`repos/<リポ名>/`にある。解決できなければユーザーに確認する。`git -C repos/<リポ名> remote get-url origin`から`org/repo`を導出する。
2. 本文を組み立て、一時ファイルに書く:

```markdown
## 論点

問いの形で書く。「〜すべきか?」

## 保留の理由

なぜ今決めなかったか。

## 判断に必要な材料

これが揃ったら議論できる、というもの。

## 関連

ADR・Issue・PRへのリンク。
```

3. `gh issue create -R <org/repo> --title "<題名>" --body-file <一時ファイル> --label topic`で起票する。`topic`ラベルがなければ先に`gh label create topic -R <org/repo> --description "未決の論点"`を実行する。ラベル作成が権限等で失敗したらラベルなしで起票してその旨を報告する。
4. 起票したURLを報告する。
