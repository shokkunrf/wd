# runbook: ホストの準備と運用の手順

wdでworkspaceとinstanceを扱うときに、人がホストで行う手順を、wd 2.0.0の動きに沿って書く。仕様は[workspace仕様](design/workspace-spec.md)と[instance仕様](design/instance-spec.md)にある。2.0.0がまだ仕様に追いついていないところは、本文でそう書く。

2.0.0のコマンドは`init`、`validate`、`up`、`down`、`open`である。`close`、`ls`、`set`と、`up --check`、PRやIssueを指す`open`は無い。

controlは、workspaceの定義である`workspace.yaml`と`.devcontainer/`を持つリポである。workspaceは、`workspace.yaml`が定めるリポの組である。workspaceを、ホストの`<root>/workspaces/<呼び名>/`にコンテナとともに作ることを、実体化と呼ぶ。instanceは、workspaceの中に目的ごとに作る作業場で、各リポのworktreeを持つ。名義は、コンテナの中のgitと`gh`が使うGitHubのアカウントで、名義台帳`~/.config/wd/identities.yaml`にキーを付けて書く。発行サービスは、名義のトークンを発行するホストのサービスである。

この文書の`<root>`は`wd init --root`で決めたディレクトリ、`<呼び名>`はそのホストでworkspaceを指す名前、`<name>`は`workspace.yaml`の`name`、`<instance名>`はinstanceの名前である。`<呼び名>`と`<instance名>`と名義のキーは、2文字以上30文字以下で、英小文字で始め、英小文字と数字とハイフンで書く。ハイフンを続けず、ハイフンで終えない。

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

wdはshokkunrf/wdのReleaseから入れる。入れるバージョンは、Releaseのタグ`v2.0.0`で指す。

```sh
curl -fsSL https://github.com/shokkunrf/wd/releases/download/v2.0.0/install.sh | sh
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
git clone --depth 1 --branch v2.0.0 https://github.com/shokkunrf/wd.git /tmp/wd-service
/tmp/wd-service/service/install
rm -rf /tmp/wd-service
```

利用者がログインしていない間も発行サービスが動くように、Lingerを有効にしておく。

```sh
loginctl enable-linger
```

### GitHub Appと名義台帳

2.0.0で使える名義は、GitHub Appだけである。Appの作り方と入れ方は[GitHubのドキュメント](https://docs.github.com/en/apps)にある。wdが求めるのは次のとおりである。

- Appは、`repos`のリポの持ち主のアカウントかorganizationで作り、そこに入れる。2.0.0では、`repos`のリポはすべて同じ持ち主のものにする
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
- ホストのClaude Codeを、workspaceの`.wd/claude/`に向けて動かさない。そこはコンテナが書ける場所である
- 既定ブランチへの変更は、PRで取り込む。コンテナの中では、既定ブランチへのpushをpre-pushのhookが拒む
- 同じ`wt/<instance名>`のブランチを、2つのマシンや2つのworkspaceで同時に触らない。マシンを移るときは、commitしてpushしてから移る
- コンテナの中のClaude Codeには、workspaceに割り当てた専用のアカウントでログインする。主アカウントではログインしない。ログインの資格情報は`.wd/claude/`に置かれ、コンテナの中から読めるためである

## 新しいworkspaceの流れ

controlの既定ブランチに、1で置くものが既にあれば、4から行う。

1. controlのリポの直下に`workspace.yaml`と`.devcontainer/`を置く。キーと書式はworkspace仕様の「workspace.yaml」と「生成物」の節に、imageの要件は「featureとバージョン」の節の「imageに要るもの」にある。controlには、instanceのスキルが読む`docs/adr/README.md`と`.github/ISSUE_TEMPLATE/topic.md`も置く。中身はworkspaceごとに決めてよい。ただし、`docs/adr/README.md`には番号の付け方を、`topic.md`のfront matterには`labels`を書く。2つのファイルの役目は、workspace仕様の「controlが持つ規約とテンプレート」の小節にある
2. controlの作業ツリー(コンテナの中のinstanceのworktreeか、ホストの普通のclone)で`wd validate`を打ち、`workspace.yaml`の書式を確かめる。`.devcontainer/`は`wd up`で初めて検査される
3. PRを出し、既定ブランチにマージする。originが空なら、最初のcommitを既定ブランチに直接pushする。wdが適用するのは、originの既定ブランチの先頭にある`workspace.yaml`と`.devcontainer/`だけである。instanceのスキルが読むのも、originの既定ブランチのものである
4. ホストで`wd up <controlのURL> --identity <名義のキー>`を打つ。URLは`git@github.com:<owner>/<repo>.git`か`https://github.com/<owner>/<repo>.git`で書く。`.git`は省いてよい。呼び名は`workspace.yaml`の`name`になる。違う呼び名にするときは`--name <呼び名>`を足す
5. コンテナの中のClaude Codeにログインする。手順は「Claude Codeのログイン」の節にある
6. `wd open <呼び名> <instance名>`でinstanceを開く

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

ログインはworkspaceごとに1回行う。ログインの状態は`<root>/workspaces/<呼び名>/.wd/claude/`に置かれ、`wd down`と`wd up`の後も残る。

```sh
devcontainer exec --workspace-folder <root>/workspaces/<呼び名> --config <root>/workspaces/<呼び名>/.devcontainer/devcontainer.json -- claude auth login
```

表示されたURLをブラウザで開いて承認し、表示されたコードを貼る。

## 日々の操作

| したいこと | 操作 |
| --- | --- |
| instanceを開く | `wd open <呼び名> <instance名>`。表示されたURLを、スマホかブラウザで開く。instanceが無ければ作られ、全リポに`wt/<instance名>`のブランチが切られる。セッションが既に動いていれば、URLは表示されず、端末から入るコマンドだけが表示される。そのときは前に表示されたURLを開く |
| 会話を続ける | 同じ`wd open <呼び名> <instance名>`を打つ。セッションが終わっていれば、前の会話の続きから起動する。新しい目的には新しいinstance名を付ける |
| セッションを終える | セッションの中で`/exit`を打つ。スマホのアプリで接続を切っても、セッションは終わらない |
| 端末から入る | `wd open`が最後に表示する`devcontainer exec … -- tmux attach -t '=wd-<instance名>'`を打つ |
| 使わない間、コンテナを消しておく | `wd down <呼び名>`を打つ。コンテナとネットワークは消え、`<root>/workspaces/<呼び名>/`のリポとinstanceとログインは残る。セッションは終わる。また使うときは`wd up <呼び名>`を打つ |
| workspaceとinstanceの一覧を見る | `ls <root>/workspaces/`と`ls <root>/workspaces/<呼び名>/instances/`を打つ |
| ホストを再起動した後 | `wd up <呼び名>`を打ってから`wd open <呼び名> <instance名>`を打つ。コンテナは同じものが起動する |
| 名義を変える | `wd up <呼び名> --identity <別のキー>`を打つ。コンテナは1つの名義で動くので、コンテナがあれば、作り直す必要があるというエラーになる |
| wdのバージョンを入れ替える | 入れるバージョンのタグの`install.sh`でwdを入れ直し、同じタグの`service/install`で発行サービスを入れ直す。続けて各workspaceで`wd up <呼び名>`を打つ。コンテナがあれば、中のwdはコンテナを作り直さないと替わらないので、作り直す必要があるというエラーになる |
| 発行サービスのunit`wd-token.socket`を再起動した後 | 各workspaceで`wd down <呼び名>`と`wd up <呼び名>`を打つ |
| `workspace.yaml`か`.devcontainer/`の変更をマージした後 | 各ホストで`wd up <呼び名>`を打つ。マージしただけでは反映されない。生成物が変われば、作り直す必要があるというエラーになる |
| `wd up`が、コンテナを作り直す必要があるというエラー(`… must be recreated …`)になったとき | エラーのメッセージの`wd down`と`wd up`を打つ。セッションは終わるが、リポの作業は消えない |

## instanceを閉じる

2.0.0には`wd close`が無い。instanceは消さずに置いておけばよい。消すときは、コンテナの中で次を行う。

1. セッションを`/exit`で終える
2. 各リポで、commitしていない変更と、pushしていないcommitが無いことを確かめる

```sh
devcontainer exec --workspace-folder <root>/workspaces/<呼び名> --config <root>/workspaces/<呼び名>/.devcontainer/devcontainer.json -- sh -c '
  cd /workspaces/<name>/instances/<instance名>/repos &&
  for r in *; do echo "== $r"; git -C "$r" status --short; git -C "$r" log --oneline HEAD --not --remotes; done'
```

3. `== <リポ名>`の行のほかに何か表示されたら、pushするか、捨ててよいか決める
4. 各リポのworktreeとローカルの`wt/<instance名>`を消し、instanceのディレクトリを消す。`NOTES.md`、`artifacts/`、`CLAUDE.md`も消えるので、残したいものは先に移す

```sh
devcontainer exec --workspace-folder <root>/workspaces/<呼び名> --config <root>/workspaces/<呼び名>/.devcontainer/devcontainer.json -- sh -ec '
  cd /workspaces/<name>
  for r in instances/<instance名>/repos/*; do
    b="repos/$(basename "$r").git"
    git -C "$b" worktree remove "$PWD/$r"
    git -C "$b" branch -D wt/<instance名>
  done
  rm -rf instances/<instance名>'
```

`worktree remove`は、変更か追跡していないファイルがあるとエラーになり、スクリプトはそこで終了する。原因を除いてから、同じコマンドを打ち直す。

instanceの中で`wt/<instance名>`とは別の名前で切ったブランチは、workspaceで共有するbareリポ`/workspaces/<name>/repos/<リポ名>.git`に残る。`<リポ名>`は`workspace.yaml`の`repos`の`name`である。要らなければ、コンテナの中で`git -C /workspaces/<name>/repos/<リポ名>.git branch -D <ブランチ名>`で消す。

会話の記録はinstanceのパスごとに`.wd/claude/`に残るので、消したinstanceと同じ名前でinstanceを開くと、前の会話の続きから起動する。続きから始めたいときを除き、名前は使い回さない。

## workspaceをホストから消す

1. コンテナが稼働中のうちに、instanceごとに、作業がpushされていることを、「instanceを閉じる」の節の1つ目のコマンドで確かめる。2.0.0の`wd down`はこれを確かめず、`down`の後はコンテナの中で確かめられない
2. 専用アカウントのトークンを失効させたいときは、コンテナの中で`claude auth logout`を打つ

```sh
devcontainer exec --workspace-folder <root>/workspaces/<呼び名> --config <root>/workspaces/<呼び名>/.devcontainer/devcontainer.json -- claude auth logout
```

3. `wd down <呼び名>`を打つ
4. `rm -rf <root>/workspaces/<呼び名>`を打つ。コンテナのrootが作ったファイルで失敗したら、sudoで消す

controlのコピー`<root>/controls/github.com/<owner>/<repo>.git`は残る。`<owner>`と`<repo>`は小文字にしたものである。同じURLでまた`wd up`すれば作り直される。二度と`up`しないなら、`rm -rf <root>/controls/github.com/<owner>/<repo>.git`で消す。エラーで終わった最初の`up`や、途中で終了させられた`up`が残したものも、同じく消してよい。`repos`のリポのうち、どのマシンのworkspaceも使わなくなったものは、GitHub Appのインストール先から外す。

### controlのworkspace.yamlを消した後

controlの既定ブランチから`workspace.yaml`を消すと、`wd up`はエラーになり、コンテナを起動できない。実体化の後に`workspace.yaml`の`name`が変わったときも同じである。workspaceは、エラーのメッセージの手順で消す。専用アカウントのトークンの失効と、controlのコピーとGitHub Appのインストール先の後始末は、上と同じである。

## 別のマシンでの実体化

別のマシンでも、ホストの準備(秘密鍵の配置と名義台帳を含む)をしてから`wd up <controlのURL> --identity <名義のキー>`を打ち、Claude Codeにログインする。実体はマシンごとに作り、マシンの間で同期しない。名義はマシンごとに選ぶ。
