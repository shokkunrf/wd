# instance仕様

workspace層はworkspace仕様`docs/design/workspace-spec.md`が扱い、instanceの内部はこの文書が扱う。workspace層とは、ホストの配置、controlのコピー、workspace.yaml、生成物、コマンド、コンテナの中のwdの動詞、instanceの名前とブランチの導出、instance.lockの書式、ポート帯の割り当ての命令、`internal open`と`internal close`の手順である。instanceの内部とは、`instances/<instance名>/`の中にあるファイルとゾーン、閉じるときの検査と退避、ポート帯の使い方、名義と資格情報がコンテナにどう届くか、複数のマシンで作業するときの規則、検査項目である。土台はADR-0002で、ADR 0008から0016が改めた後の内容で書く。ADRと矛盾するときはADRが正で、ADRに無い細部はworkspace仕様とこの文書が正である。ADRは非公開のshokkunrf/autopilot-sandboxの`docs/adr/`にあり、`ADR-<番号>`はその決定を指す。`shokkunrf/autopilot-sandbox#<番号>`も、そのリポのIssueである。両方に書いてある事柄はworkspace仕様が正で、この文書はその節を指す。

この文書のパスはすべてコンテナの中のもので、ホストの配置は現れない。`<name>`はworkspace.yamlの`name`、`<instance名>`はinstance名、`<リポ名>`はrepos[]の`name`である。

## 1. 命名

instance名は[workspace仕様の名前の書式](workspace-spec.md#名前の書式)に従う。合わない名前は変換せず、名前を表示してエラーにする。instanceはrepos[]のリポと、リポごとの基点の組である。

| 名前 | 例 | 備考 |
| --- | --- | --- |
| 人が付けた名前か、Issueから導いた`<リポ名>-<N>` | `notify-queue`、`sandbox-60` | 名前を与えたときは導出しない。別の名前を自動で付けない |
| PRから導いた`<リポ名>-<N>`。IssueかPRかで書式を変えない。別々のリポのPRが複数ならリポ名順に`-`で連結 | `wd-16`、`sandbox-12-wd-16` | 人は名付けない。導いた名前が30文字を超えればエラーにする。切り詰めない |

- 名前の導出表、purposeの決め方、`open`が受ける引数の書式は、[workspace仕様のinstanceの名前とブランチ](workspace-spec.md#instanceの名前とブランチ)と[open](workspace-spec.md#open)を見る。
- 同じ名前のinstanceがあれば、要求したrefsがinstance.lockの`refs`と同じならセッションを開き直し、違えば両方を表示してエラーにする。開き直しでは`internal open`はfetchもworktreeの移動もinstance.lockの書き換えもせず、セッションを開き直すだけである。旧lockをアーカイブする規則は無い。PRのheadが進んだ後に検証し直すときは`close`してから`open`する。
- ブランチ。どのinstanceも全リポに`wt/<instance名>`を切り、どのリポを編集するかを名前で限定しない。基点は、PRを指したリポではそのPRのhead、それ以外のリポでは`origin/wt/<instance名>`があればそれ、無ければdefault_refである。基点の表と、残ったローカルの`wt/<instance名>`の扱いは、[workspace仕様のブランチと基点](workspace-spec.md#ブランチと基点)を見る。
- pre-push hookは保護ブランチへの直接pushだけを拒む。保護ブランチはそのbareの`origin/HEAD`が指すブランチである。`origin/HEAD`が無いか、originのブランチを指さないときは、保護ブランチが分からないので、すべてのpushを拒む。判定するbareは、gitがhookに渡す`GIT_DIR`である。controlの`adr/*`ブランチにもpushできる。ADRのPRを出すためである。`core.hooksPath`の設定の手順は[workspace仕様の`internal up`](workspace-spec.md#internal-up)を見る。
- instance名に予約の接頭辞は無く、ブランチ名の書式は上の`wt/<instance名>`だけである。
- 名前から導く識別子。tmuxのセッション名は`wd-<instance名>`である。ミドルウェアのリソース名、DB名やスキーマ名、を使うworkspaceでは`<workspace>_<instance>`で、`<workspace>`はworkspace.yamlの`name`、`<instance>`はinstance名の`-`を`_`に替えたものである。リソースを作るのも消すのもworkspaceのシステムの側で、§4を見る。

## 2. workspace.yamlとinstance.lock

workspace.yamlはcontrolの直下にあるworkspaceの定義で、キーは`name`、`control`、`agent`、`repos`の4つである。`identity`と`image`はキーではなく、あればvalidateを通らない。名義は§5を見る。キー表、値の書式、受け付けるYAMLの書式は[workspace仕様のworkspace.yaml](workspace-spec.md#workspaceyaml)を見る。コンテナの中で読むworkspace.yamlは、`internal up`が適用して`.wd/workspace.yaml`にコピーしたもので、`internal open`はこれを読む。controlのリポ名は、コンテナの中では`/workspaces/<name>/.wd/workspace.yaml`の`control`から取る。スキルとコンテナの中の`set`と、`internal up`を除く`internal`の各動詞はそこを読む。instanceの中で`wd set`を打つと、その`control`が指す`repos/<controlのリポ名>/workspace.yaml`に書く。書く先の導き方は[workspace仕様のset](workspace-spec.md#set)を見る。適用されるのはcontrolのoriginの既定ブランチにマージされたものだけである。

instance.lockは`instances/<instance名>/`にあり、`internal open`が書く。ホストは開かない。書き出すときは`set`の出力の書式を使い、読むときは受け付けるYAMLの書式で読む。例は[workspace仕様のinstanceの名前とブランチ](workspace-spec.md#instanceの名前とブランチ)を見る。instanceの記録はinstance.lockだけである。purposeはCLAUDE.mdに書くだけで、ファイルには残さない。

instance.lockはinstanceの解決済みの状態の唯一の置き場で、横断の台帳は無い。キーは4つである。

| キー | 値 |
| --- | --- |
| `created_at` | 作成時刻。UTCのISO 8601 |
| `port_base` | 割り当てたポート帯の開始番号。§4を見る |
| `refs` | キーはrepos[]の`name`、値は`pr:<N>`。PRを指したリポだけを書く |
| `sha` | キーはrepos[]の`name`、値は作成時の基点のcommitの40桁のSHA。全リポを持つ |

`sha`は未pushの検査の基点になる。`internal up`がworktreeを足すのは各instanceのlockの`sha`に無いリポで、基点はdefault_refである。足すと`sha`にエントリが増え、除くと`sha`と`refs`のエントリが減る。

4つあるrefの書式のうち、次だけを使う。

| 書式 | 使う場所 |
| --- | --- |
| `branch:<ブランチ名>` | workspace.yamlのrepos[]の`default_ref`。`refs`に無いリポの基点 |
| `pr:<N>` | instance.lockの`refs`の値。`internal open`が`refs/pull/<N>/head`をfetchして解決する |
| `tag:`、`sha:` | 使わない。解決したcommitはinstance.lockの`sha`に持つ |

## 3. instance内部のゾーン制

instanceはコンテナの中の`/workspaces/<name>/instances/<instance名>/`にある。コンテナへのマウントとworkspaceのディレクトリ構成は[workspace仕様の配置](workspace-spec.md#配置)を見る。

```
/workspaces/<name>/instances/<instance名>/
├── instance.lock
├── CLAUDE.md
├── .claude/
├── NOTES.md
├── artifacts/
└── repos/<リポ名>/      # 共有bareのworktree。controlも同じ構成
```

| ゾーン | 実体 | 書く者 | `close`のとき |
| --- | --- | --- | --- |
| 定義層 | instance.lock、CLAUDE.md、`.claude/` | `internal open`が作る。CLAUDE.mdと`.claude/`はwdの実行ファイルが持つ雛形から作り、埋めるのはinstance名、purpose、リポ名とそのブランチである。`.claude/skills/`には実行ファイルが持つスキルを書く。instance.lockの`sha`と`refs`は`internal up`も増減する | 破棄する。instance.lockを退避するかは未決。shokkunrf/autopilot-sandbox#49で決める |
| 人のゾーン | NOTES.md | `internal open`が空で作り、人とagentが書く | 退避の方法は未決。shokkunrf/autopilot-sandbox#49で決める |
| 作業ゾーン | `repos/<リポ名>/`。`/workspaces/<name>/repos/<リポ名>.git`の共有bareから作ったworktree。controlも`repos/<controlのリポ名>/`で同じ構成 | `internal open`が作り、`internal up`がrepos[]の増減に合わせて足し引きする | dirtyと未pushを検査する。下を見る |
| 成果物ゾーン | `artifacts/` | `internal open`が空で作り、人とagentが置く。残したいものはここに置く、が唯一の規則である | 退避の方法は未決。shokkunrf/autopilot-sandbox#49で決める |
| それ以外 | 上に無いファイルとディレクトリ | 人とagent | 退避の対象にするかは未決。shokkunrf/autopilot-sandbox#49で決める。残したいものは`artifacts/`に置く。`instances/<instance名>/`ごと消える |

- 退避はコンテナの中で、controlのbareのブランチへcommitする。何をどこへ退避し、どのブランチにcommitするかは未決。shokkunrf/autopilot-sandbox#49で決める。workspaceごと消すときにwdが行う退避は無く、instanceごとに`close`で退避してから`down`し、workspaceのディレクトリを手で消す。手順は[workspace仕様のworkspaceをホストから消す](workspace-spec.md#workspaceをホストから消す)を見る。
- `close`は`--force`が無ければ、各リポのworktreeのdirtyと未pushを検査し、1件でもあれば「退避されていない作業がある」というエラーにする。dirtyと未pushの定義と命令は[workspace仕様の`internal check`](workspace-spec.md#internal-check)と`internal close`を見る。PRを指したリポも同じで、無条件に破棄する規則は無い。
- `--force`は検査を飛ばし、`git worktree remove --force`で外す。`--force`のときの退避は未決。shokkunrf/autopilot-sandbox#49で決める。
- 作業ゾーンのcheckoutは共有bareのworktreeなので、ディレクトリを消すだけでは足りず、`git worktree remove`と`git worktree prune`で登録を外す。`wt/<instance名>`ブランチを消すかは未決。shokkunrf/autopilot-sandbox#49で決める。順序は[workspace仕様のclose](workspace-spec.md#close)と[`internal close`](workspace-spec.md#internal-close)を見る。
- pre-push hookは共有bareの`core.hooksPath`で設定するので、instanceごとには置かない。

## 4. ポート帯

ポート帯は全instanceに割り当てる。ポートを使うかどうかをworkspace.yamlで宣言するキーは無い。割り当てと排他は`internal open`がコンテナの中で行い、ホストは関与しない。中央の台帳は持たず、使用中の帯は同じworkspaceの`instances/*/instance.lock`の`port_base`から導く。

| 項目 | 値 |
| --- | --- |
| 開始番号 | 10000から100刻み。10000、10100、10200の順 |
| 幅 | 100。帯は開始番号から開始番号に99を足したポートまで |
| 開始番号の上限 | 32600。空きが無ければ「ポート帯が尽きた」というエラーにする |
| 検査の範囲 | 同じworkspaceの中だけ |
| ロック | `/workspaces/<name>/.wd/port.lock`。順番待ちの排他にだけ使い、中身は持たない |
| 記録 | `instance.lock`の`port_base` |

手順は、ロックを取る、`instances/*/instance.lock`の`port_base`を集める、使われていない最小の開始番号を候補にする、候補の帯の100個のポートにコンテナの中でLISTEN中のものが1つでもあれば次の開始番号に進む、新しいinstanceの`instance.lock`に`port_base`を書いてロックを外す、の順である。命令と実測の仕方は[workspace仕様のポート帯](workspace-spec.md#ポート帯)を見る。

LISTENの実測は、閉じたinstanceのプロセスが残って帯を使っていることを見つけるためである。検査の範囲は同じworkspaceの中だけで、コンテナごとにネットワークが分かれ、ホストにポートを公開しないので、他のworkspaceとの競合とホストの競合は扱わない。既存のinstanceを開き直すときは割り当てない。instanceを消せば`instance.lock`も消えるので、その帯は次の割り当てで再利用する。

帯の中のどのポートを何に使うかはwdが定めない。workspaceのシステムの側が`port_base`からの決まった差で決める。DB名やスキーマ名の分け方も同じくwdが定めず、workspaceのシステムの側が§1の`<workspace>_<instance>`の規則で決める。リソースの作成と削除と残った接続の扱いもworkspaceの側の責務である。ミドルウェアをサイドカーとして足す手段は未決。shokkunrf/autopilot-sandbox#65で決める。

## 5. 実行環境の細目

- 名義。ホストが選んで生成物に記録した名義台帳のキーが、コンテナの名義である。ホストは生成のときに、そのキーのエントリの`login`と`email`を生成composeの`environment:`に`GIT_AUTHOR_NAME`、`GIT_COMMITTER_NAME`、`GIT_AUTHOR_EMAIL`、`GIT_COMMITTER_EMAIL`として書き、キーを`WD_IDENTITY`として書く。app型もuser型も同じ方法で渡し、セッション起動時の注入は無い。コンテナは1名義で動き、名義を変えると`down`してから`up`で作り直す。記録は[workspace仕様の生成物の記録項目](workspace-spec.md#生成物の記録項目)、環境変数の表は[workspace仕様の生成物](workspace-spec.md#生成物)、選び方は[workspace仕様の名義と資格情報](workspace-spec.md#名義と資格情報)を見る。
- 資格情報。コンテナの中の`git`と`gh`は、名義の型を問わず発行ソケット`/wd/token.sock`からトークンを得る。発行を頼むのはcredential helperの`/usr/local/wd/wd internal credential`と、`gh`のshimの`/usr/local/wd/gh`で、`WD_IDENTITY`と`WD_TOKEN_REPOS`を添えて発行を頼む。`WD_TOKEN_REPOS`はrepos[]の全リポである。app型のトークンはその一覧に限定され1時間で失効し、user型は開発者のトークンの範囲のままである。キャッシュは`/dev/shm`だけでディスクに置かない。`GH_TOKEN`と`SSH_AUTH_SOCK`は生成物に無い。経路と発行サービスが返すものは[workspace仕様の名義と資格情報](workspace-spec.md#名義と資格情報)を、`gh`のshimとhelperの動きは[workspace仕様のfeatureとバージョン](workspace-spec.md#featureとバージョン)を見る。
- gitの経路。生成composeの`GIT_CONFIG_*`でcredential helperの登録と、`git@github.com:`から`https://github.com/`への`insteadOf`が置かれるので、コンテナの中のgitはhttpsだけで動く。sshを使わないので、SSHの鍵はコンテナに入らず、known_hostsは書かない。`safe.directory`は書かない。コンテナに渡さないものは[workspace仕様の資格情報の経路](workspace-spec.md#資格情報の経路)を見る。
- Claude認証。置き場は環境変数`CLAUDE_CONFIG_DIR`が指す`/workspaces/<name>/.wd/claude`で、コンテナが所有する。ホストはこの場所を作らず、読まず、検査しない。ログインはコンテナの中で人が行う。ログインの状態は、`open`がセッションの起動の前に、コンテナの中の`claude auth status`の終了コードで確かめる。環境変数は[workspace仕様の生成物](workspace-spec.md#生成物)を、ログインの確かめ方と初回画面の扱いは[workspace仕様のopen](workspace-spec.md#open)を、決定はADR-0028を見る。
- 場所の判定とインストール先。コンテナには`WD_WORKSPACE`としてworkspace.yamlの`name`が渡り、instanceのパスは`/workspaces/$WD_WORKSPACE/instances/<instance名>/`である。コンテナの中のwdと`gh`のshimとhookは`/usr/local/wd/`にあり、credential helperはその`/usr/local/wd/wd internal credential`である。wdのfeatureが`/usr/local/wd`をPATHの先頭に置く。ホストはPATHに頼らず`/usr/local/wd/wd`を絶対パスで呼ぶ。

## 6. 複数のマシンで作業するときの規則

- workspace.yamlと`.devcontainer/`はcontrolでgitで共有し、実体は各マシンで`wd up <URL> --identity <キー>`で実体化する。実体のファイル同期はしない。別のマシンでの実体化の手順はrunbookにある。
- `internal open`はworktreeを作る前に全リポのbareをoriginからfetchし、PRを指していないリポでは`origin/wt/<instance名>`があればそれを基点にする。pushしてあれば、別のマシンで同じ名前の`open`が続きから始まる。ホストの`open`はcontrolのコピーをfetchしない。
- 同じ`wt/<instance名>`を同時に触るのは1マシンまでである。移る前にcommitしてpushする。pushせずに移ると、移った先では古い`origin/wt/<instance名>`から切られ、元のマシンで`close`すると、残ったcommitが未pushとして検出され、エラーになる。
- マシンを跨いで持ち運びたくなる情報は、instanceの外(リポやIssue)に出すべき情報である。NOTES.mdもDBも持ち運ばない。
- 名義はマシンごとに選ぶ。複数のマシンが共通の名義を持つ保証は無く、同じworkspaceの成果物にマシンによって違う名義が現れうる。[workspace仕様の名義と資格情報](workspace-spec.md#名義と資格情報)を見る。

## 7. 検査項目

検査の置き場は4つである。ホストの前提検査は[workspace仕様の前提検査](workspace-spec.md#前提検査)を見る。コンテナと生成物の不一致は`up`と`down`がコンテナのラベルのハッシュと今の生成物のハッシュで判定し、dirtyと未push、発行ソケットが無効になっていること、lockに無い帯のLISTENは`internal check`が調べる。`internal check`は`up`の手順10と`down`が呼ぶ。Claudeのログインの状態は、`open`がセッションの起動の前にコンテナの中で確かめる。[workspace仕様のopen](workspace-spec.md#open)を見る。instanceを閉じるときのdirtyと未pushは`internal close`が調べる。どちらも[workspace仕様のコンテナの中のwd](workspace-spec.md#コンテナの中のwd)を見る。workspace仕様のコマンド表に診断だけを行うコマンドは無く、`up --check`は`up`から生成物の書き込みとコンテナの操作を除いたものである。

instanceの中の検査項目は次のとおりである。

| 何が起きるか | どこで見つけるか |
| --- | --- |
| 取り違え。同じリポのworktreeがinstanceの数だけあるので、別のinstanceの`repos/<リポ名>/`で作業しうる | 人が確かめる。cwdに`instances/<instance名>/`が含まれることと、tmuxのセッション名`wd-<instance名>`で確かめる |
| 共有bare。`/workspaces/<name>/repos/<リポ名>.git`はworkspaceの全instanceの土台で、1つのinstanceからbareの設定やrefを書き換えると全instanceに効く。`core.hooksPath`を外すとpre-push hookが効かなくなる | 次の`internal up`が`core.hooksPath`を書き直す |
| lockに無い帯のLISTEN。開始番号が10000から32600の帯のうち、どのinstance.lockの`port_base`でもない帯のポートをLISTENしているプロセスは、割り当ての外の使用か、閉じたinstanceの残ったプロセスである。ポート帯の割り当てはLISTENの実測で使われている帯を飛ばすので新しいinstanceは失敗しないが、帯が無駄になる | `internal check`の報告の項目である |
| 名義の一致。稼働中のセッションの名義は、コンテナを作ったときに生成composeの`environment:`から渡された値で、tmuxのサーバは`devcontainer exec`を跨いで生きるので途中で変わらない。生成物の記録の名義と一致しないことがある | 一致検査の相手は生成物の記録である。コンテナのラベル`wd.identity`と生成物の記録の`wd.identity`が違えば、`ls`は「再作成待ち」を添え、`up`は「再作成が要る。`down`してから`up`」というエラーにする。[workspace仕様の名義の選び直し](workspace-spec.md#名義の選び直し)と[ls](workspace-spec.md#ls)を見る |
| 発行ソケットが無効になること。ホストの発行サービスのunitを再起動すると、稼働中のコンテナから`/wd/token.sock`への接続が切れ、`git`と`gh`がトークンを得られなくなる | `up`の前提検査の試し発行はホストの側を確かめ、コンテナの中からの接続は`internal up`と`internal check`が試す。失敗すれば「発行ソケットが無効になっている。`down`してから`up`」である。gitとghの資格情報の経路は発行ソケットだけなので、他の資格情報の生存の検査は無い |
| Claude認証。ログインの状態は、コンテナが動いてからでないと確かめられない。置き場は`/workspaces/<name>/.wd/claude`で、ホストは作らず、読まず、検査しない | `open`が稼働中のコンテナの中で`devcontainer exec`で`claude auth status`を呼び、0以外なら「Claudeにログインしていない」と表示し、ログインのコマンド行を案内してエラーにする。[workspace仕様のopen](workspace-spec.md#open)を見る |
| フォルダを信頼するかの確認。claudeの確認に答えていないと、tmuxのセッションは生きたまま確認の画面で待ち続けるので、セッションの生存だけでは起動の成功と判定できない | 画面の確認を見つけて`open`が答え、答えられなければ接続のコマンド行を案内してエラーにする。[workspace仕様のセッションの起動](workspace-spec.md#セッションの起動)を見る |
