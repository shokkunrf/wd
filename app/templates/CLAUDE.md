# {{instance}}

{{purpose}}

## 組

workspace `{{workspace}}` のinstance。リポとブランチは次のとおり。controlは`repos/{{control}}/`。

{{repos}}

## 環境

- コンテナの中。gitのpushと`gh`は、発行サービスが出すworkspaceの名義のトークンで通る。トークンを表示しない
- 既定ブランチへのpushはpre-push hookが拒む

## 境界

- 編集するのは`repos/`の下のcheckout、`NOTES.md`、`artifacts/`だけ。他のinstanceと`/workspaces/{{workspace}}/repos/*.git`には触れない
- instanceを消すと、`artifacts/`と`NOTES.md`も消える。残したいものは、消す前に移す

## 規約

- 判断と経過は`NOTES.md`に書く
- スキルは`.claude/skills/`にある
