---
name: babysit-pr
description: PRが人間レビュー可能になるまで見守る。CI失敗の修正・レビュー指摘への対応と返信・再レビュー依頼をループし、収束したらdraftをopenにして人間へ渡す。
disable-model-invocation: true
---

# PRの見守り

PRを「人間がレビューする価値のある状態」まで機械的に引き上げる。CIとボットレビューの往復を人間の代わりに消化し、**マージ判断だけを人間に残す**。

## 前提の解決

- 引数: PRの番号・URL・ブランチ名。
- instanceルートから呼ばれる前提。PRのheadリポジトリから`org/repo`を解決し、`repos/`配下の対応するcheckoutを特定して、以降のgit操作は`git -C repos/<repo>`で行う。checkoutが見つからなければユーザーに確認する。push権限があること。

## ループ

収束条件: **CI全passかつ、未解決スレッドが「要人間判断」として理由返信済みのもののみ**。これを満たすまで以下を繰り返す。最大3周。

1. **CIの完了を待つ**: `gh pr checks <PR> --watch`。ただし成否判定はexit codeに頼らず`gh pr checks <PR> --json name,state,bucket,link`のbucketで行う。checksなしもcheck失敗も同じexit 1になるため。push直後はchecks登録前で`no checks reported`エラーになることがある: 30秒待ってリトライし、それでも同じなら「CI未設定」としてCI条件は満たしたと見なす。
2. **失敗があれば修正**: GitHub Actionsの失敗はchecksのlinkからrun-idを取り、`gh run view <run-id> --log-failed`でログを読む。Actions以外のcheckはlink先を参照する。原因を分析して修正、commit、push。**場当たり的にテストを弱める・スキップする修正は禁止**。その判断が必要なら人間に確認する。
3. **未解決の指摘を取得**: スレッドの解決状態はRESTでは取れないためGraphQLを使う。`gh api graphql --paginate`で`pullRequest.reviewThreads(first: 100)`から`nodes { id isResolved path comments(first: 1) { nodes { body } } }`と`pageInfo`を取り、**paginationを回し切って**`isResolved: false`のスレッドを列挙する。取りこぼしは収束の誤判定になる。
4. **指摘ごとに対応**。threadIdは手順3の`id`をそのまま使う:
   - 妥当な指摘 → 修正してpushし、`addPullRequestReviewThreadReply` mutationでスレッドにcommit hash付きで返信、`resolveReviewThread` mutationでresolveする。`gh pr comment`はPR全体へのコメントでありスレッド返信にならないので使わない。
   - 妥当でない、または設計判断が要る指摘 → 修正せず同じ方法で理由を返信し、**「要人間判断」としてresolveせずに残す**。収束条件では除外扱い。
5. **再レビュー依頼**。botにより手段が異なる:
   - CodeRabbit: `gh pr comment <PR> --body "@coderabbitai review"`。全体レビューは`full review`。
   - Copilot: `gh pr edit <PR> --add-reviewer "@copilot"`。gh v2.88以降。古いghでは`gh api repos/{owner}/{repo}/pulls/<PR>/requested_reviewers -f 'reviewers[]=copilot-pull-request-reviewer[bot]'`。レビュー済みだとAPI再依頼が発火しないことがあり、その場合は新しいcommitのpushで再レビューが走る。

## 終了

- **収束**: draftなら`gh pr ready <PR>`でopenにし、人間レビュアーへ依頼する。「要人間判断」として残した指摘を一覧で報告する。
- **非収束**: 3周しても収束しない、または同じ失敗が繰り返される場合は止めて状況を報告する。無限に回さない。

## 境界

- **マージはしない。**人間の領分。
- force-pushしない。レビュー履歴を壊さない。
- レビュー観点`REVIEW.md`のbotへの渡し方はbotごとに異なる: CodeRabbitは再レビュー依頼コメントで参照を指示でき、恒常的な観点は`.coderabbit.yaml`に書く。Copilotはコメントでの指示を受け付けず、`.github/copilot-instructions.md`から参照させる設定が必要。未設定ならその旨を人間に報告する。
