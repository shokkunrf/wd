# runbook: ホストの準備と運用の手順

wdでworkspaceとinstanceを扱うときに、人がホストで行う手順を、wd 2.1.0-rc.2の動きに沿って書く。仕様は[workspace仕様](design/workspace-spec.md)と[instance仕様](design/instance-spec.md)にある。2.1.0-rc.2がまだ仕様に追いついていないところは、本文でそう書く。

2.1.0-rc.2のコマンドは`init`、`validate`、`up`、`down`、`new`、`exec`、`open`、`delete`である。`ls`、`set`と、`up --check`は無い。

controlは、workspaceの定義である`workspace.yaml`と`.devcontainer/`を持つリポである。workspaceは、`workspace.yaml`が定めるリポの組である。workspaceを、ホストの`<root>/workspaces/<呼び名>/`にコンテナとともに作ることを、実体化と呼ぶ。instanceは、workspaceの中に目的ごとに作って捨てる作業場で、各リポのworktreeを持つ。エージェントは、Claude Codeのような、コードを書くAIのCLIである。名義は、コンテナの中のgitと`gh`が使うGitHubのアカウントで、名義台帳`~/.config/wd/identities.yaml`にキーを付けて書く。発行サービスは、名義のトークンを発行するホストのサービスである。

この文書の`<root>`は`wd init --root`で決めたディレクトリ、`<呼び名>`はそのホストでworkspaceを指す名前、`<name>`は`workspace.yaml`の`name`、`<instance名>`はinstanceの名前である。`<呼び名>`と`<name>`と`<instance名>`と名義のキーは、2文字以上30文字以下で、英小文字で始め、英小文字と数字とハイフンで書く。ハイフンを続けず、ハイフンで終えない。

## ホストの準備

### 要るもの

| 必要なもの | 条件 |
| --- | --- |
| OS | Linux x86_64。systemdのuserのunitが動くこと |
| docker | `docker`と`docker compose`(v2)が、sudoなしで実行できること |
| devcontainer CLI | `devcontainer`が実行できること。Node.jsがあれば`npm install -g @devcontainers/cli`で入る |
| git | 2.32以上 |
| curl | wdのインストールと発行サービスで使う |
| openssl | 発行サービスが使う |

`wd up`は、devcontainer CLI、docker、gitのバージョン、名義台帳、発行サービスへの試し発行、Lingerを前提検査で確かめる。欠けているものがあれば、それを示してエラーにする。名義台帳のエントリが読めないときは、試し発行を行わない。

### wdのインストール

wdはshokkunrf/wdのReleaseから入れる。入れるバージョンは、Releaseのタグ`v2.1.0-rc.2`で指す。

```sh
curl -fsSL https://github.com/shokkunrf/wd/releases/download/v2.1.0-rc.2/install.sh | sh
wd --version
```

- インストール先は既定で`/usr/local/bin`である。変えるときは、そのディレクトリを先に作り、`curl … | WD_INSTALL_DIR=<dir> sh`と打つ。インストール先に書けなければ、`install.sh`がsudoを使う

### rootの作成

```sh
wd init --root <root>
```

- `<root>`は絶対パスで書く。`<root>`の下に`controls/`と`workspaces/`ができ、`~/.config/wd/config.yaml`にrootが書かれる
- `~/.config/wd/identities.yaml`が無ければ、名義台帳の雛形が書かれる。あれば触らない
- 1つのホストで使うrootは1つである
- 環境変数`WD_ROOT`は設定しない。設定すると、`config.yaml`より優先される
- rootとその祖先に`.git`があってはいけない

### 発行サービスのインストール

発行サービスは、ホストのsystemd userのunit`wd-token.socket`である。wdリポの`service/install`で入れる。ホストのwdと同じバージョンのタグのものを使う。

```sh
git clone --depth 1 --branch v2.1.0-rc.2 https://github.com/shokkunrf/wd.git /tmp/wd-service
/tmp/wd-service/service/install
rm -rf /tmp/wd-service
```

利用者がログインしていない間も発行サービスが動くように、Lingerを有効にしておく。

```sh
loginctl enable-linger
```

### GitHub Appと名義台帳

2.1.0-rc.2で使える名義は、GitHub Appだけである。Appの作り方と入れ方は[GitHubのドキュメント](https://docs.github.com/en/apps)にある。wdが求めるのは次のとおりである。

- Appは、`repos`のリポの持ち主のアカウントかorganizationで作り、そこに入れる。2.1.0-rc.2では、`repos`のリポはすべて同じ持ち主のものにする
- 権限は、Repository permissionsのContents、Issues、Pull requests、WorkflowsをRead and writeにする。Workflowsは、`.github/workflows/`の下を変えるcommitのpushに要る。与えると、コンテナの中で書かれたworkflowが、マージの前、人が見るより先に動き、そのリポのsecretを読める。workflowを変えないなら与えない。Webhookは使わない
- インストール先は、`repos`の各リポだけにする。controlのリポも`repos`の1つである。アカウントの全リポ(All repositories)は選ばない。発行サービスがトークンをどのリポに限るかは、コンテナの中からの申告で決まる。そのため、コンテナが得られるトークンの範囲をコンテナの外から絞れるのは、Appのインストール先だけである。`repos`にリポを足すときは、マージの前にAppのインストール先に足す。前提検査の試し発行はcontrolのリポだけで行うので、足し忘れても前提検査は通ってしまう。その後、`wd up`がコンテナの中でリポを取得するときか、コンテナの中でgitや`gh`を使うときにエラーになる
- 秘密鍵は`~/.config/wd/`に置き、権限を600にする。リポの中には置かない

`~/.config/wd/identities.yaml`に名義を書く。

```yaml
identities:
  bot:
    type: github-app
    app_id: 123456
    installation_id: 7890123
    pem: /home/me/.config/wd/bot.pem
    login: my-app[bot]
    email: 234567+my-app[bot]@users.noreply.github.com
```

- `bot`は名義のキーで、`wd up --identity`に渡す
- `app_id`はAppのID、`installation_id`はインストールのIDで、インストールの設定ページのURL`…/settings/installations/<数字>`の末尾の数字である。どちらも整数で書く。`pem`は秘密鍵の絶対パスで書く。`~`は使えない
- `<slug>`は、AppのURL`https://github.com/apps/<slug>`の末尾の部分である。`login`は`<slug>[bot]`、`email`は`<ID>+<slug>[bot]@users.noreply.github.com`である。`<ID>`はbotのユーザーのIDで、`https://api.github.com/users/<slug>%5Bbot%5D`の`id`である。`app_id`とは違う
- 字下げと書式は例のとおりにし、値を引用符で囲まない。発行サービスは、例の書式の行しか読まない
- `wd up`の試し発行が`issue failed: HTTP …`でエラーになったら、Appのインストール先にcontrolのリポがあるか、`app_id`と`installation_id`が正しいか、`pem`がそのAppの秘密鍵かを確かめる。GitHubが返した理由は`journalctl --user -t wd-token-issuer`に出る

## ホストでの作業の規約

- ホストで、workspaceのディレクトリ`<root>/workspaces/<呼び名>/`の中でgitを実行しない。コンテナは中のリポを書き換えられ、設定やhookに、ホストで実行されるものを仕込めるためである。リポの操作はコンテナの中で行う
- `<root>/workspaces/<呼び名>/.devcontainer/`は生成物である。手で書き換えない。変えるときはcontrolの`.devcontainer/`を変える
- `<root>/controls/`は、wdがcontrolのコピーを置く場所である。人は触らない。消してよいのは、「workspaceをホストから消す」の手順の中だけである
- ホストのエージェントを、workspaceの`.wd/claude/`や`.wd/auth/`に向けて動かさない。どちらもコンテナが書ける場所である
- 既定ブランチへの変更は、PRで取り込む。コンテナの中では、既定ブランチへのpushをpre-pushのhookが拒む
- 同じ`wt/<instance名>`のブランチを、2つのマシンや2つのworkspaceで同時に触らない。マシンを移るときは、commitしてpushしてから移る
- コンテナの中のエージェントには、workspaceに割り当てた専用のアカウントでログインする。主アカウントではログインしない。ログインの資格情報は`.wd/claude/`や`.wd/auth/`に置かれ、コンテナの中から読めるためである

## 新しいworkspaceの流れ

controlの既定ブランチに`workspace.yaml`と`.devcontainer/`が既にあれば、6から行う。

1. controlのcloneの直下で`wd init --workspace <name>`を打つ。`workspace.yaml`と、`.devcontainer/`の`devcontainer.json`と`Dockerfile`の雛形ができる。ホストでは、`<root>`の外のcloneで打つ
2. `workspace.yaml`の`CHANGE_ME`を書き換える。`agent:`は、wdにClaude Codeを入れさせるなら`claude`、そうでなければ`none`にする。変えるところは、雛形のコメントに書いてある。`none`の使い方は「エージェントを自分で入れる、または使わない(`agent: none`)」の節にある。キーと書式は、workspace仕様の「workspace.yaml」と「生成物」の節に、imageの要件は「featureとバージョン」の節の「imageに要るもの」にある
3. `agent: claude`なら、instanceのスキルが読む`docs/adr/README.md`と`.github/ISSUE_TEMPLATE/topic.md`も置く。中身はworkspaceごとに決めてよい。ただし、`docs/adr/README.md`には番号の付け方を、`topic.md`のfront matterには`labels`を書く。2つのファイルの役目は、workspace仕様の「controlが持つ規約とテンプレート」の小節にある
4. `wd validate`を打ち、`workspace.yaml`の書式を確かめる。`.devcontainer/`は`wd up`で初めて検査される
5. PRを出し、既定ブランチにマージする。originが空なら、最初のcommitを既定ブランチに直接pushする。wdが適用するのは、originの既定ブランチの先頭にある`workspace.yaml`と`.devcontainer/`だけである。instanceのスキルが読むのも、originの既定ブランチのものである
6. ホストで`wd up <controlのURL> --identity <名義のキー>`を打つ。URLは`git@github.com:<owner>/<repo>.git`か`https://github.com/<owner>/<repo>.git`で書く。`.git`は省いてよい。呼び名は`workspace.yaml`の`name`になる。違う呼び名にするときは`--name <呼び名>`を足す
7. エージェントにログインする。手順は、`agent: claude`なら「Claude Codeのログイン」の節に、`agent: none`なら「エージェントを自分で入れる、または使わない(`agent: none`)」の節にある
8. instanceを作る。`agent: claude`なら`wd open <呼び名> <instance名>`、`agent: none`なら`wd new <呼び名> <instance名>`を打つ

### 試し用のcontrolリポ

マージの前の`workspace.yaml`と`.devcontainer/`ではコンテナを起動できない。できるのは`wd validate`までである。imageが取得できるかとコンテナが立つかを確かめるときは、試し用のcontrolリポを使う。

1. 試し用のリポを作る
2. 試す`workspace.yaml`の`repos`のうち、`control:`が指すものの`url`を、試し用のリポのURLにする
3. GitHub Appのインストール先に、試し用のリポを足す
4. 試し用のリポの既定ブランチに、`workspace.yaml`と`.devcontainer/`をpushする
5. `wd up <試し用のリポのURL> --identity <名義のキー> --name <試し用の呼び名>`を打つ
6. 確かめ終えたら`wd down <試し用の呼び名>`を打ち、`rm -rf <root>/workspaces/<試し用の呼び名>`で消す。`<root>/workspaces/<試し用の呼び名>/`ができる前に`up`がエラーになったときは、ディレクトリは無いので、`down`も`rm -rf`も要らない
7. 試し用のリポのcontrolのコピーを消す。手順は「workspaceをホストから消す」の節にある
8. GitHub Appのインストール先から、試し用のリポを外す

## Claude Codeのログイン

`agent: claude`のworkspaceで、workspaceごとに1回行う。ログインの状態は`<root>/workspaces/<呼び名>/.wd/claude/`に置かれ、`wd down`と`wd up`の後も残る。

```sh
devcontainer exec --workspace-folder <root>/workspaces/<呼び名> --config <root>/workspaces/<呼び名>/.devcontainer/devcontainer.json -- claude auth login
```

表示されたURLをブラウザで開いて承認し、表示されたコードを貼る。

## エージェントを自分で入れる、または使わない(`agent: none`)

`agent: none`では、wdはエージェントを入れず、設定せず、起動しない。`wd open`は使えないので、`wd new`でinstanceを作り、`wd exec`でコマンドを実行する。

エージェントを使うときは、controlの`.devcontainer/`で入れ、認証と設定の置き場を`/workspaces/<name>/.wd/auth/`の下にする。コンテナを作り直しても、ログインが残る。Claude Codeを入れるときの`devcontainer.json`の例は次のとおりで、`wd init --workspace`の雛形にも、コメントで入っている。

```json
"features": {
  "ghcr.io/shokkunrf/devcontainer-features/claude-code:1": {}
},
"containerEnv": {
  "CLAUDE_CONFIG_DIR": "/workspaces/<name>/.wd/auth/claude"
},
"postCreateCommand": "mkdir -p /workspaces/<name>/.wd/auth/claude"
```

ログインは、「Claude Codeのログイン」の節のコマンドで行う。Claude Codeでなければ、`claude auth login`を、使うエージェントのコマンドに替える。

エージェントは、`wd exec <呼び名> <instance名> -- claude`のように起動する。端末を閉じると終わる。閉じた後も動かし続けるには、imageに`tmux`を入れ、`wd exec <呼び名> <instance名> -- tmux new -A -s <セッション名>`で開いたセッションの中で起動する。

`agent: claude`から変えてログインを引き継ぐときは、`CLAUDE_CONFIG_DIR`を`/workspaces/<name>/.wd/claude`にする。

## 日々の操作

| したいこと | 操作 |
| --- | --- |
| instanceを作る | `wd new <呼び名> <instance名>`を打つ。全リポに`wt/<instance名>`のブランチが切られる。`agent: claude`なら、`wd open`だけで作れる |
| 作業を始める(`agent: claude`) | `wd open <呼び名> <instance名>`を打ち、表示されたURLを、スマホかブラウザで開く。セッションが既に動いていれば、URLは表示されず、端末から入るコマンドだけが表示される。そのときは前に表示されたURLを開く |
| 作業を続ける(`agent: claude`) | 同じ`wd open <呼び名> <instance名>`を打つ。セッションが終わっていれば、前の会話の続きから起動する。新しい目的には、新しい名前のinstanceを作る |
| セッションを終える | セッションの中で`/exit`を打つ。スマホのアプリで接続を切っても、セッションは終わらない |
| 端末からセッションに入る | `wd open`が最後に表示する`devcontainer exec … -- tmux attach -t '=wd-<instance名>'`を打つ |
| instanceの中でコマンドを実行する | `wd exec <呼び名> <instance名> -- <コマンド>`を打つ。シェルを開くには、コマンドに`sh`を渡す。端末を閉じると、コマンドも終わる |
| PRの内容で作業する | 「PRの内容で作業する」の節の手順を行う |
| instanceを消す | 「instanceを消す」の節の手順を行う |
| 使わない間、コンテナを消しておく | `wd down <呼び名>`を打つ。コンテナとネットワークは消え、`<root>/workspaces/<呼び名>/`のリポとinstanceとログインは残る。セッションは終わる。また使うときは`wd up <呼び名>`を打つ |
| workspaceとinstanceの一覧を見る | `ls <root>/workspaces/`と`ls <root>/workspaces/<呼び名>/instances/`を打つ |
| ホストを再起動した後 | `wd up <呼び名>`を打つ。コンテナは同じものが起動する。`agent: claude`なら、セッションは終わっているので、`wd open`で開き直す |
| 名義を変える | `wd up <呼び名> --identity <別のキー>`を打つ。コンテナは1つの名義で動くので、コンテナがあれば、作り直す必要があるというエラーになる |
| wdのバージョンを入れ替える | 入れるバージョンのタグの`install.sh`でwdを入れ直し、同じタグの`service/install`で発行サービスを入れ直す。続けて各workspaceで`wd down <呼び名>`、`wd up <呼び名>`の順に打つ。コンテナの中のwdは、コンテナを作り直さないと替わらないためである。セッションは終わるが、リポとinstanceとログインは残る。`agent: claude`なら、`wd open`で開き直す。コンテナが稼働中に`wd up`を先に打つと、エラーになり、`wd down`に`--force`が要る |
| wdを2.0.0に戻す | 先に、2.0.0より後のwdで作ったinstanceを「instanceを消す」の手順で消す。2.0.0では開けないためである。`agent: none`のworkspaceは2.0.0で扱えないので、「workspaceをホストから消す」の手順で、workspaceごと消す。その後、wdを入れ替える |
| 発行サービスのunit`wd-token.socket`を再起動した後 | 各workspaceで`wd down <呼び名>`と`wd up <呼び名>`を打つ |
| `workspace.yaml`か`.devcontainer/`の変更をマージした後 | 各ホストで`wd up <呼び名>`を打つ。マージしただけでは反映されない。生成物が変われば、作り直す必要があるというエラーになる |
| `wd up`が、コンテナを作り直す必要があるというエラー(`… must be recreated …`)になったとき | エラーのメッセージの`wd down`と`wd up`を打つ。セッションは終わるが、リポの作業は消えない |
| `wd up`を強制終了した後、`config.lock`の`File exists`というエラーになり続けるとき | コンテナの中で、エラーが示すbareリポの`config.lock`だけを消し、`wd up <呼び名>`を打つ |
| `wd up`を強制終了した後、`repos`から外したリポのエラーになり続けるとき | コンテナの中で、エラーが示すworktreeのディレクトリかbareリポを消し、`wd up <呼び名>`を打つ。worktreeでは、先に`git status`を打ち、削除のほかに変更があれば保存する。`.git`が無ければ、自分のファイルが無いことを見て確かめる |

## PRの内容で作業する

instanceを作った直後に、PRのリポのworktree`repos/<リポ名>/`で、次の2つを打つ。`<リポ名>`は`workspace.yaml`の`repos`の`name`、`<N>`はPRの番号である。

```sh
git fetch origin refs/pull/<N>/head
git reset --keep FETCH_HEAD
```

ホストからは、`wd exec <呼び名> <instance名> -- sh`でシェルを開き、`cd repos/<リポ名>`を打ってから行う。checkoutしているブランチは`wt/<instance名>`のままで、その先頭がPRの先頭になる。

- 作業を始めた後に打つと、pushしていないcommitがブランチから外れる。先にpushするか、別のinstanceを作る
- 先に`git status`で、変更が無いことを確かめる。commitしていない変更は、PRの内容にすると変わるファイルにあれば`git reset`がエラーになり、別のファイルにあればそのまま残る
- `.gitignore`の対象のファイルやディレクトリは、PRに同じパスのファイルがあれば、確認なしに上書きされる。ディレクトリは中身ごと消える
- PRが更新されたら、同じ2つをもう一度打つ
- PRにcommitを積むには、`git push origin HEAD:<PRのブランチ>`を打つ。forkからのPRには使えない

## instanceを消す

1. instanceで動いているプロセスを終了させる。wdが終了させるのは、`wd open`のセッションだけである
2. `wd delete <呼び名> <instance名>`を打つ。全リポのworktree、ローカルのブランチ`wt/<instance名>`、`NOTES.md`、`artifacts/`、`CLAUDE.md`、`.claude/`が消える

commitしていない変更、pushしていないcommit、空でない`NOTES.md`と`artifacts/`、wdが作ったものでないファイルのどれかが残っていれば、何も消さずに、残っているものを表示してエラーになる。pushするか、ホストの`<root>/workspaces/<呼び名>/`の外に移してから、もう一度打つ。全部捨ててよければ、`--force`を付ける。2.0.0で作ったinstanceでは、`instance.lock`と`CLAUDE.md`がいつも残っているものとして表示されるので、表示がその2つだけなら`--force`を付ける。

次のものは、確かめずに消える。

- リポの`.gitignore`の対象。`.env`や、対象の場所にcloneしたリポも含む
- `CLAUDE.md`と`.claude/skills/`のwdのスキルに書き足したもの

instanceの中で`wt/<instance名>`とは別の名前で切ったブランチは、workspaceで共有するbareリポ`/workspaces/<name>/repos/<リポ名>.git`に残る。stashも同じである。`wd delete`が知らせるのは、instanceでcheckoutしているブランチだけで、ほかのブランチとstashは知らせない。要らないブランチは、コンテナの中で`git -C /workspaces/<name>/repos/<リポ名>.git branch -D <ブランチ名>`で消す。

Claude Codeの会話の記録はinstanceのパスごとに残るので、消したinstanceと同じ名前で`wd open`を打つと、前の会話の続きから起動する。続きから始めたいときを除き、名前は使い回さない。

## workspaceをホストから消す

1. コンテナが稼働中のうちに、各instanceを「instanceを消す」の手順で消す
2. 別の名前で切ったブランチのpushしていないcommitと、stashが残っていないことを確かめる。`== <リポ名>.git`の行のほかに何か表示されたら、pushするか、捨ててよいか決める。ブランチは、コンテナの中で`git -C /workspaces/<name>/repos/<リポ名>.git push origin <ブランチ名>`を打てばpushできる。stashは、instanceを作り、そのリポのworktreeで`git stash pop`を打って取り出す。2.1.0-rc.2の`wd down`はこれを確かめない。`down`の後は、コンテナの中で確かめられない

```sh
devcontainer exec --workspace-folder <root>/workspaces/<呼び名> --config <root>/workspaces/<呼び名>/.devcontainer/devcontainer.json -- sh -c '
  cd /workspaces/<name>/repos &&
  for r in *.git; do echo "== $r"; git -C "$r" log --oneline --branches --not --remotes; git -C "$r" for-each-ref refs/stash; done'
```

3. エージェントの専用アカウントのトークンを失効させたいときは、コンテナの中でログアウトする。Claude Codeなら、次を打つ

```sh
devcontainer exec --workspace-folder <root>/workspaces/<呼び名> --config <root>/workspaces/<呼び名>/.devcontainer/devcontainer.json -- claude auth logout
```

4. `wd down <呼び名>`を打つ
5. `rm -rf <root>/workspaces/<呼び名>`を打つ。コンテナのrootが作ったファイルで失敗したら、sudoで消す

controlのコピー`<root>/controls/github.com/<owner>/<repo>.git`は残る。`<owner>`と`<repo>`は小文字にしたものである。同じURLでまた`wd up`すれば作り直される。二度と`up`しないなら、`rm -rf <root>/controls/github.com/<owner>/<repo>.git`で消す。エラーで終わった最初の`up`や、途中で終了させられた`up`が残したものも、同じく消してよい。`repos`のリポのうち、どのマシンのworkspaceも使わなくなったものは、GitHub Appのインストール先から外す。

### controlのworkspace.yamlを消した後

controlの既定ブランチから`workspace.yaml`を消すと、`wd up`はエラーになり、コンテナを起動できない。実体化の後に`workspace.yaml`の`name`が変わったときも同じである。workspaceは、上の手順で消す。コンテナが停止しているときは、先に`docker ps -a --filter label=com.docker.compose.project.working_dir=<root>/workspaces/<呼び名>/.devcontainer`でIDを調べ、`docker start <ID>`で起動する。コンテナが既に無いときは、作業が残っているかを確かめられないまま、上の5を行う。`name`が変わったworkspaceは、消した後に`wd up <controlのURL> --identity <名義のキー>`で作り直す。

## 別のマシンでの実体化

別のマシンでも、ホストの準備(秘密鍵の配置と名義台帳を含む)をしてから`wd up <controlのURL> --identity <名義のキー>`を打ち、エージェントにログインする。実体はマシンごとに作り、マシンの間で同期しない。名義はマシンごとに選ぶ。
