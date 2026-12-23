# workspace仕様

## 目的と範囲

この文書はwdのworkspace層の仕様である。workspace層とは、ホストの上にcontrolのコピーとworkspaceのディレクトリを置き、開発コンテナを起動し、instanceを開く入口までを指す。instanceの内部のうちゾーンと退避は`docs/design/instance-spec.md`が扱う。instanceの名前とブランチ、instance.lock、ポート帯はこの文書が扱う。ホスト準備、ホストでの作業の規約、新しいworkspaceの流れ、別のマシンでの実体化は`docs/runbook.md`が扱う。

この文書は、コマンド名、フラグ名、workspace.yamlのキー名、パスを具体的に挙げて書く。wdのコマンドが「エラーにする」「エラーになる」とは、表示する文を標準エラーに出し、終了コード1で終わることである。エラーにするときに示すもの、表示するもの、案内するものは、すべてその表示する文に含める。

ADRと矛盾するときはADRが正で、ADRに無い細部はこの文書が正である。ADRは非公開のshokkunrf/autopilot-sandboxの`docs/adr/`にあり、`ADR-<番号>`はその決定を指す。`shokkunrf/autopilot-sandbox#<番号>`は、同じリポのIssueを指す。読むのはwdを実装するagentと人である。

この文書が対象にするのは、ホストからもコンテナからもURLで届くcontrolと部品のリポだけである。次は対象外である。

| 対象外 | 決める場所 |
| --- | --- |
| ホストのディレクトリにあるリポ。controlでも部品でも | shokkunrf/autopilot-sandbox#47 |
| wdが用意する、サイドカーとホストへのポート公開の手段。featureとDockerfileはcontrolの`.devcontainer/`で足す | shokkunrf/autopilot-sandbox#65 |

wdが配る実行物は1つの実行ファイルで、役割はサブコマンドだけで決まる。ADR-0020を見る。

この文書で使う語は次のとおりである。

| 語 | 意味 |
| --- | --- |
| workspace | 一緒に開発する1組のリポと、それを定めるworkspace.yamlと、ADRとtopicを持つcontrolをまとめた単位。利用者が選ぶ唯一の名詞 |
| control | workspaceの記憶を担うリポ。workspace.yaml、`.devcontainer/`、ADR、topic、ADRの規約、topicのテンプレートを持つ。workspaceと1対1 |
| 部品 | workspaceが扱うコードのリポ。repos[]の要素。controlもrepos[]の一員で、コンテナの中では部品と同じ構成で持つ |
| workspace.yaml | controlの直下にあるworkspaceの定義。適用するのはoriginの既定ブランチの先頭にあるものだけ |
| controlの`.devcontainer/` | controlの直下にある開発コンテナの定義。devcontainer.jsonと、Dockerfileなどのローカルのファイルから成る。workspace.yamlと並ぶworkspaceの定義で、適用するのはoriginの既定ブランチの先頭にあるものだけ。コードリポがcontrolを兼ねるときは、リポ単体の開発環境の`.devcontainer/`と同じものである。生成物の節を見る |
| instance | 目的ごとに作って捨てる作業場。中身はinstance仕様 |
| 呼び名 | そのホストの`$WD_ROOT`の中だけでworkspaceを指す名前。呼び名の節を見る |
| workspaceのディレクトリ | `$WD_ROOT/workspaces/<呼び名>/`。workspaceの実体を置くディレクトリ構成 |
| controlのコピー | ホストだけが触るcontrolのbare。controlのコピーの節を見る |
| 識別子 | controlのURLから導く3成分。controlのコピーの節を見る |
| 生成物 | wdが書く`.devcontainer/`の中身。compose.yamlとdevcontainer.jsonと、controlの`.devcontainer/`から写したファイル。生成物の節を見る |
| 記録 | 生成物のcompose.yamlの`services.dev.labels`に置く5つのラベルの組。ホストが選んだcontrolの識別子と名義、生成時のworkspace.yamlの`name`とリポ名の一覧、生成物のハッシュ。生成物の記録項目の節を見る |
| 名前の書式 | 呼び名、instance名、リポ名などの書式。呼び名の節を見る |
| ホスト所有、コンテナ所有 | 書けるのがホストだけの場所か、コンテナだけの場所か。配置の節を見る |
| `gh`のshim | `PATH`で本来の`gh`より前に置かれ、発行ソケットから得たトークンを`GH_TOKEN`に載せて本来の`gh`を実行する`/usr/local/wd/gh`。ADR-0020の「ghの代理」である。featureとバージョンの節を見る |

## 配置

### ホストの書き込み先

ホストのwdが書くのは`~/.config/wd/`と`$WD_ROOT`の2つだけである。`~/.config/wd/`は秘密鍵と名義台帳と`config.yaml`の置き場で、人が置き、wdは消さない。`$WD_ROOT`は選択と作業状態の置き場で、中身はすべてwdが作り、wdが消せる。`$WD_ROOT`の中に人が置くものは無い。

| パス | 中身 | 書く者 | wdの扱い |
| --- | --- | --- | --- |
| `~/.config/wd/config.yaml` | キーは`root:`の1つ。`$WD_ROOT`の保存した値 | `wd init --root <dir>` | 読む。消さない |
| `~/.config/wd/identities.yaml` | 名義台帳。エントリのキーは名前の書式に従う。ファイルの書式はworkspace.yamlの節の受け付けるYAMLの書式を見る | 雛形は`wd init`が書き、中身は人が書く | 読む。消さない |
| `~/.config/wd/<app>.pem` | github-app型の名義の秘密鍵。権限600 | 人 | 読まない。読むのは発行サービスだけ |

`config.yaml`は名義台帳と同じ書式で書く。書式はworkspace.yamlの節の受け付けるYAMLの書式を見る。

発行サービスのファイルは次にある。wdのコマンドはこれらを書かない。置くのはwdリポの`service/install`である。発行サービスは環境変数`WD_ROOT`を読まず、`config.yaml`だけを読む。発行サービスはホストのwdの実行ファイルのサブコマンドで、unitがそのサブコマンドで起動する。ホストのwdのインストールはバージョンの対応と未公開の検出の節を見る。サブコマンドの名前は未決。#24で決める。

| パス | 中身 |
| --- | --- |
| `~/.config/systemd/user/wd-token.socket`と`~/.config/systemd/user/wd-token@.service` | 発行サービスのunit |
| `$XDG_RUNTIME_DIR/wd/token.sock` | 発行ソケット。ログイン中だけ存在する |

### rootの解決

`$WD_ROOT`は次の順で決める。既定の場所は持たない。

| 順 | 出どころ | 意味 |
| --- | --- | --- |
| 1 | 環境変数`WD_ROOT` | `config.yaml`より優先する。運用では使わない。同期の節のrootは1つを見る |
| 2 | `~/.config/wd/config.yaml`の`root:` | 保存した値。`wd init --root <dir>`が書く |
| 3 | どちらも無い | 「rootが決まっていない」というエラーにし、`wd init --root <dir>`を案内する |

`up`が読む`$WD_ROOT`は、`..`の成分を持たない絶対パスである。持てばエラーにする。生成物のcompose.yamlに書くので、`image`と`build`の中の文字列と同じく、0x00から0x1F、0x7F、U+0080からU+009F、U+2028、U+2029、U+FFFE、U+FFFFを含めばエラーにする。`.`の成分と重なった`/`は、生成物とdevcontainer CLIに渡すときに除く。`wd init --root <dir>`は、`<dir>`が`..`を持てば、存在する最も近い祖先をrealpathで解決し、残りを字句の上で正規化した絶対パスを`config.yaml`に書く。`..`をカーネルと同じに解決し、生成物とdevcontainer CLIに渡すパスを文字列のまま比べられるようにするためである。

rootかその祖先に`.git`という名前のファイルかディレクトリがあれば拒む。祖先は文字列のままのパスとrealpathの両方で辿る。realpathは、存在する最も近い祖先まで解決してそこから辿る。文字列のままのパスは`/`まで全部辿る。gitは呼ばない。rootを解決するすべてのコマンド、つまり`init --root`・`up`・`up --check`・`down`・`ls`・`open`・`close`とホストの`set`が、同じ関数でrootを解決し、同じ文言でエラーになる。文言は「rootがgitの作業ツリーの中にある」と見つけたパスで、どのコマンドでも同じである。後から祖先に`.git`ができた場合もエラーにするので、その`.git`を消すかrootを移してから使う。`init`は`--root`の値を同じ検査に通し、`config.yaml`を書く前に検査し、通らなければ書かない。ホストの`set`が`$WD_ROOT`を解決できないときの扱いはsetの節を見る。

`$WD_ROOT`と`$WD_ROOT/controls/`と`$WD_ROOT/workspaces/`は`wd init --root <dir>`が作る。`up`は`$WD_ROOT`が無ければ「rootが無い」と`wd init --root <dir>`を案内してエラーにする。`$WD_ROOT/controls/<host>/<owner>/`と`$WD_ROOT/workspaces/<呼び名>/`は`up`が作る。

コンテナの中のwdは`$WD_ROOT`も`~/.config/wd/`も読まない。実行場所の節を見る。

### `$WD_ROOT`のディレクトリ構成

```
~/.config/wd/                    # 秘密鍵と名義台帳とconfig.yaml。人が置き、wdは消さない
├── identities.yaml
├── <app>.pem
└── config.yaml                  # root: $WD_ROOTの値。環境変数WD_ROOTがこれより優先する
$WD_ROOT/                        # 選択と作業状態。全部wdが作り、消せる
├── controls/<host>/<owner>/<repo>.git    # controlのコピー。workspaceごとに1つ。利用者は打たない
└── workspaces/<呼び名>/          # 既定はworkspace.yamlのname。.devcontainer/.. をそのまま /workspaces/<name> にrwでbind
    ├── .devcontainer/           # 生成物。ホストが書き、コンテナには:roで重ねる
    │   ├── compose.yaml, devcontainer.json
    │   ├── Dockerfileなど          # controlの.devcontainer/から写したファイル
    │   └── devcontainer-lock.json   # controlのlockを種にし、CLIが書き足す
    ├── repos/<name>.git         # 全リポの共有bare。controlも部品もここ
    ├── instances/<instance>/    # repos/<name>/ instance.lock CLAUDE.md .claude/ NOTES.md artifacts/
    └── .wd/                     # port.lockとworkspace.yamlとclaude/。ポート帯のロックと、internal upが適用したworkspace.yamlのコピーと、Claude Codeの認証と設定の置き場。コンテナの中のwdとスキルはcontrolのリポ名をここから取る。コンテナ所有
```

各ディレクトリの書く者と消す者は次のとおりである。

| パス | 中身 | 書く者 | 消す者 |
| --- | --- | --- | --- |
| `$WD_ROOT/controls/<host>/<owner>/<repo>.git` | controlのコピー。作業ツリーを持たないbare。workspaceごとに1つ | ホストの`up`と`up --check` | 次の`up <URL>`が消して作り直す。不要なら人が手で消す |
| `$WD_ROOT/workspaces/<呼び名>/` | workspaceのディレクトリ。コンテナに丸ごとbindする | 最初の`up`が作る | `down`の後に人が`rm -rf`で丸ごと消す。workspaceをホストから消すの節を見る |
| `$WD_ROOT/workspaces/<呼び名>/.devcontainer/` | 生成物。`compose.yaml`と`devcontainer.json`と、controlの`.devcontainer/`から写したファイル | ホストの`up` | 人がworkspaceのディレクトリごと消す |
| `$WD_ROOT/workspaces/<呼び名>/.devcontainer/devcontainer-lock.json` | featureの版の固定。コンテナを作るときにwdがcontrolのlockと同じにし、その後はdevcontainer CLIが書き足す。生成物の比較の外 | wdとdevcontainer CLI | wdがコンテナを作るときの規則で書き、消す。人がworkspaceのディレクトリごと消す |
| `$WD_ROOT/workspaces/<呼び名>/repos/<name>.git` | 全リポの共有bare。controlも部品も同じ構成 | コンテナの中のwd | コンテナの中のwd。人がworkspaceのディレクトリごと消す |
| `$WD_ROOT/workspaces/<呼び名>/instances/<instance>/` | instance。中身はinstance仕様 | コンテナの中のwd | コンテナの中のwd。人がworkspaceのディレクトリごと消す |
| `$WD_ROOT/workspaces/<呼び名>/.wd/` | `port.lock`と`workspace.yaml`と`claude/`。ポート帯の割り当てのロックと、`internal up`が適用したworkspace.yamlのコピーと、Claude Codeの認証と利用者単位の設定と会話の記録。コンテナの中の`set`とスキルと、`internal up`を除く`internal`の各動詞は、controlのリポ名をこのコピーの`control:`から取る。`claude/`は環境変数`CLAUDE_CONFIG_DIR`が指す場所で、ホストは作らず、読まず、検査しない | コンテナの中のwdと、コンテナの中のClaude Code | コンテナの中のwd。人がworkspaceのディレクトリごと消す |

所有の規則は次のとおりである。

- ホスト所有は`~/.config/wd/`と`$WD_ROOT/controls/`と`$WD_ROOT/workspaces/<呼び名>/.devcontainer/`の3つ。コンテナは書けない。
- コンテナ所有は`$WD_ROOT/workspaces/<呼び名>/`のそれ以外すべて。
- ホストのwdがworkspaceのディレクトリの中で書くのも消すのも`.devcontainer/`だけ。`.devcontainer/`の中でwdが消すのは、計算した生成物に無いファイルと空になったディレクトリと、コンテナを作るときの規則で消す`devcontainer-lock.json`である。ディレクトリ全体を消すのは`down`の後の人である。workspaceをホストから消すの節を見る。
- controlのコピーとworkspaceのディレクトリは別々のディレクトリの下に置く。`controls/`は利用者が打たない。
- workspaceの一覧は`$WD_ROOT/workspaces/`の直下の列挙から導く。横断の索引は持たない。
- workspaceのディレクトリの直下に`workspace.yaml`のコピーもsymlinkも置かない。人がworkspace.yamlを読むのは、controlのコピーへの`git cat-file`、GitHub、instanceのcontrolのworktreeのどれかである。
- `.devcontainer/`はdevcontainer CLIとVS Codeが既定で探す場所である。wdを通さずに起動しても同じコンテナが立つ。
- ホストのgitの相手はcontrolのコピーだけである。controlのコピーの節を見る。
- コンテナのrootのuidの扱いは未決。shokkunrf/autopilot-sandbox#64で決める。

### コンテナへのマウント

| ホスト側 | コンテナ側 | 向き | 内容 |
| --- | --- | --- | --- |
| `$WD_ROOT/workspaces/<呼び名>/` | `/workspaces/<name>` | rw | workspaceのディレクトリをそのまま |
| `$WD_ROOT/workspaces/<呼び名>/.devcontainer/` | `/workspaces/<name>/.devcontainer` | ro | 生成物の入れ子の読み取り専用bind。上の行の上に重ねる |
| `$XDG_RUNTIME_DIR/wd/token.sock` | `/wd/token.sock` | rw | 発行ソケット。ファイル単位で、生成時の絶対パスを書く |

- bindの元にするのはworkspaceのディレクトリ自身と`.devcontainer/`の2つだけ。それ以外の配下のパスをbindの元にしない。
- `<name>`はworkspace.yamlの`name`である。コンテナの中のパスは`name`だけから決まり、ホストの配置に左右されない。呼び名も`$WD_ROOT`もコンテナに現れない。
- `.devcontainer`の入れ子の読み取り専用bindは、コンテナの中から生成物を書けなくするためのものである。composeに書く行の書式は生成物の節を見る。
- コンテナの中のwdのインストール先は`/usr/local/wd/`である。featureとバージョンの節を見る。

## ホストが読むパスの一覧と検証

### ホストが読むときの規則

| 規則 | 内容 |
| --- | --- |
| 読むパス | ホストが読むのは下の表のパスだけ。それ以外の配下のパスは、読まず、書かず、bindの元にもしない |
| symlink | 辿らない。ディレクトリは`O_NOFOLLOW`と`O_DIRECTORY`で開く。ファイルは`O_NOFOLLOW`で開き、通常ファイルであることを確かめる。symlinkなら読まず書かずにエラーにする |
| realpath | 禁止領域の判定と、`wd init --root <dir>`が`..`を持つ`<dir>`を解決するときにだけ使う。禁止領域は、rootとその祖先の`.git`の判定と、ホストの`set`の書く先が`$WD_ROOT`配下かの判定の2つ |
| コンテナ由来の文字列 | コンテナ所有の場所から読んだものはデータで、実行しない。形式を検証してから使う。使い道は、コンテナを消す操作を進めるかやめるかの判断、コンテナの中で実行するコマンドの引数、表示の3つ。ホストのファイルへの書き込み、生成物の内容、ホストで実行するコマンドの選択には使わない。表示の書式は終了コードと出力の節のコンテナ由来の文字列を見る |
| git | ホストのgitの相手はcontrolのコピーの節を見る |

### 一覧

| パス | 読むもの | 開き方と検査 | 通らないとき |
| --- | --- | --- | --- |
| `~/.config/wd/config.yaml` | `root:` | 受け付けるYAMLの書式。workspace.yamlの節を見る | エラーにする |
| `~/.config/wd/identities.yaml` | 名義台帳のエントリ | 受け付けるYAMLの書式。エントリのキーは名前の書式に従う | エラーにする |
| `$WD_ROOT`とその祖先 | `.git`という名前のファイルかディレクトリの有無 | 文字列のままのパスとrealpathの両方で辿る。gitを呼ばない | エラーにする。配置の節を見る |
| `$WD_ROOT/controls/<host>/<owner>/<repo>.git` | controlのコピー。gitが`--git-dir`で読む。読むのはworkspace.yamlと`.devcontainer/`のtree | 消す前に、実ディレクトリでsymlinkでないことを確かめる | controlのコピーの節を見る |
| `$WD_ROOT/workspaces/` | 直下のエントリ名 | 書式に合わない名前は呼び名として扱わない | `up <URL>`の走査では名前を表示してエラーにする。手で消すことを案内する。`ls`の扱いはlsの節を見る |
| `$WD_ROOT/workspaces/<呼び名>/` | 直下のエントリ名だけ | 想定内は`.devcontainer`・`repos`・`instances`・`.wd`の4つ。`up`と`up --check`は想定外のエントリを名前で表示する。`.git`や`.devcontainer.json`があっても消さず、表示するだけ。名前はコンテナ由来の文字列として引用ブロックで出す | エラーにしない。続行する |
| `$WD_ROOT/workspaces/<呼び名>/.devcontainer/` | 生成物と、その中の記録 | 読む前にも書く前にも、`.devcontainer`が実ディレクトリでsymlinkでないこと、配下の各エントリが通常ファイルか実ディレクトリで、symlinkでないことを、再帰して確かめる。想定外の名前でも通常ファイルなら通す。symlinkと、通常ファイルでも実ディレクトリでもないものがあれば、名前を表示してエラーにする。今ある生成物は、計算した生成物と同じかを比べるためだけに読み、生成の入力にしない。入力にするのは記録だけで、読むたびに検査する。項目と検査は生成物の記録項目の節を見る。`devcontainer-lock.json`は読まない | 読まず書かずにエラーにする。記録が無いか検査を通らなければ「記録なし」というエラーにし、`down`してからディレクトリを手で消し、`up <URL>`で作り直すことを案内する。`ls`だけはエラーにせず、その行を「記録なし」として出す。lsの節を見る |
| `$WD_ROOT/workspaces/<呼び名>/instances/` | 直下のエントリ名だけ | `O_NOFOLLOW`と`O_DIRECTORY`で開く。symlinkなら列挙しない。書式に合わない名前は「不正な名前」の1語で表示する | 列挙しない |
| `$WD_ROOT/workspaces/<呼び名>/instances/<instance>/`配下 | 読まない | instance.lockを含め、配下のファイルはホストが開かない |  |
| `$WD_ROOT/workspaces/<呼び名>/repos/`と`.wd/` | 読まない |  |  |

`up <URL>`の走査は、`$WD_ROOT/workspaces/`の直下の各ディレクトリの記録を読み、controlの識別子を比べる。読めないディレクトリ、記録が無いか検査を通らないディレクトリ、書式に合わない名前のどれかがあれば、その名前を表示してエラーにする。記録が壊れたディレクトリには`down`してからディレクトリを手で消して`up <URL>`で作り直すことを、書式に合わない名前には手で消すことを案内する。呼び名で指す`up`は自分の記録だけを読むので、他のworkspaceが壊れていても動く。

### 外部ツールに渡すパス

- `devcontainer`を呼ぶときは常に`--workspace-folder $WD_ROOT/workspaces/<呼び名>`と`--config $WD_ROOT/workspaces/<呼び名>/.devcontainer/devcontainer.json`を明示する。`devcontainer up`には`--mount-workspace-git-root false`を付け、gitのルートを探させない。
- compose projectの名前は`wd-<呼び名>`である。project名に対する操作は、対象コンテナのラベル`com.docker.compose.project.working_dir`が`$WD_ROOT/workspaces/<呼び名>/.devcontainer`と一致するものだけを扱う。生成物の記録項目の節の自分のrootの照合を見る。ネットワーク`wd-<呼び名>_default`は、ラベル`wd.workdir`が同じ値と一致するものだけを扱う。生成物の記録項目の節のネットワークのラベルを見る。
- devcontainer CLIとVS Codeがホストでworkspaceのディレクトリに対してgitを打たないことは未確認である。QAで確かめる。

## controlのコピー

### 置き場と識別子

controlのコピーは`$WD_ROOT/controls/<host>/<owner>/<repo>.git`にある。作業ツリーを持たないbareで、ホスト所有である。ホストのgitが実行する相手はこれだけである。workspaceごとに1つ持つ。

識別子はcontrolのURLから導く3成分`<host>/<owner>/<repo>`である。`<host>`はURLの2つの書式により常に`github.com`である。各成分を小文字にそろえ、`<repo>`の末尾の`.git`は除く。一致検査と実体化済みの判定は識別子で比べる。大文字と小文字だけが違うURLは同じリポである。記録に書くcontrolの識別子もこの書式で、読むたびに下の書式を小文字で満たすことを検査する。

| URLの書式 | `<host>` | `<owner>` | `<repo>` |
| --- | --- | --- | --- |
| `https://github.com/<owner>/<repo>[.git]` | `github.com` | 次の`/`まで | 末尾まで。`.git`を除く |
| `git@github.com:<owner>/<repo>[.git]` | `github.com` | `:`と`/`の間 | 末尾まで。`.git`を除く |

### URLの扱い

受け付けるURLの書式と受け付けない書式は、workspace.yamlの節のURLの2つの書式の小節を見る。`git@`の`git`は固定で、他の利用者名は受けない。末尾の`.git`は有っても無くても同じリポとして扱う。fetchに渡すURLは最初に与えた書き方のまま保つ。小文字にそろえた識別子をURLには使わない。実体化済みのworkspaceを別の書式のURLで指しても、controlのコピーの`remote.origin.url`は変えない。

### controlのコピーの作り方

controlのコピーを作るのは、未実体化のURLの`up`と`up --check`、および実体化済みで記録の識別子が指すcontrolのコピーが無いときの`up <URL>`である。作る前に、名義台帳の検査を含む前提検査を通す。項目は前提検査の節を見る。呼び名で指した`up`はcontrolのコピーを作らない。記録の識別子が指すcontrolのコピーが無ければ「controlのコピーが無い。URLで指し直す」というエラーにする。

| 順 | 命令 |
| --- | --- |
| 1 | 識別子の位置に前からディレクトリがあれば、実ディレクトリでsymlinkでないことを確かめて消す。symlinkなら消さずにエラーにする |
| 2 | `git init --bare $WD_ROOT/controls/<host>/<owner>/<repo>.git` |
| 3 | `git --git-dir=<controlのコピー> remote add origin <URL>` |
| 4 | `git --git-dir=<controlのコピー> fetch --prune origin` |
| 5 | `git --git-dir=<controlのコピー> remote set-head origin -a` |

`git clone --bare`、`git clone <ローカルパス>`、`--filter=blob:none`は使わない。`<controlのコピー>`は`$WD_ROOT/controls/<host>/<owner>/<repo>.git`の絶対パスである。

### fetchのたびに行うこと

`up`と`up --check`のたびに、上の表の4と5を打つ。`fetch --prune`でoriginに無いrefをcontrolのコピーから消し、`set-head -a`で`origin/HEAD`をoriginの今の既定ブランチに合わせる。これで既定ブランチの改名にも、旧既定ブランチの削除にも追随する。`open`はcontrolのコピーをfetchしない。

| 結果 | 扱い |
| --- | --- |
| fetchが失敗 | URLを示して「controlに届かない」というエラーにする |
| `set-head`が失敗 | ここではエラーにしない。下の読み出しで判定する |

### workspace.yamlの読み出し

| 順 | 命令 | 判定 |
| --- | --- | --- |
| 1 | `refs/remotes/origin/`のrefの本数を見る | 1本も無ければ「originが空」というエラーにする |
| 2 | `git --git-dir=<controlのコピー> rev-parse origin/HEAD`で、`origin/HEAD`が指すcommitのSHAを`<SHA>`として取る。以降の読み出しはすべてこの`<SHA>`から行う | `origin/HEAD`が解決できなければ「`origin/HEAD`にworkspace.yamlが無い」というエラーにする |
| 3 | `git --git-dir=<controlのコピー> ls-tree <SHA> -- workspace.yaml` | 出力が0行なら「`origin/HEAD`にworkspace.yamlが無い」というエラーにする。modeが`100644`でなければ「validateを通らない」というエラーにし、modeを表示する |
| 4 | `git --git-dir=<controlのコピー> cat-file blob <SHA>:workspace.yaml` | 内容をvalidateに渡す |

`git show`は使わない。「`origin/HEAD`にworkspace.yamlが無い」というエラーにするときは、診断として`refs/remotes/origin/`の各ブランチに`ls-tree`でworkspace.yamlがあるかを見る。あれば「PRをマージする」、無ければ「自分のcloneで`wd set`しcommit・push」を案内する。診断で読んだ内容は適用しない。文言はエラーの一覧の節を見る。

### `.devcontainer/`の読み出し

`up`の手順3で、workspace.yamlの読み出しの後に行う。`<SHA>`はworkspace.yamlの読み出しの順2で取ったcommitで、workspace.yamlと同じである。workspace.yamlの読み出しでエラーになったときは、ここへ来ない。

| 順 | 命令 | 判定 |
| --- | --- | --- |
| 1 | `git --git-dir=<controlのコピー> ls-tree -r -z --long <SHA> -- .devcontainer` | 出力が0行なら「`origin/HEAD`に`.devcontainer/devcontainer.json`が無い」というエラーにする。出力が`.devcontainer`そのもの1行で、つまりディレクトリでなければ、「`.devcontainer`がディレクトリでない」とmodeを表示してエラーにする |
| 2 | 出力の各行のmodeとパス名と大きさを、生成物の節のcontrolの`.devcontainer/`から写すものの表で検査する。`.devcontainer/devcontainer-lock.json`も同じ表で検査する。個数と内容の合計は、devcontainer.jsonと`.devcontainer/devcontainer-lock.json`を入れて数える | 最初に見つかった1件でエラーにし、パスと理由を表示する |
| 3 | `.devcontainer/devcontainer.json`の行があること | 無ければ手順1と同じ文でエラーにする |
| 4 | `git --git-dir=<controlのコピー> cat-file blob <objectのid>`で、写す各ファイルとdevcontainer.jsonを読む。`<objectのid>`は順1の出力にある各行のものを使い、`<SHA>:<パス>`では引かない | 内容を検査するのはdevcontainer.jsonだけである。検査は生成物の節のcontrolのdevcontainer.jsonの検査を見る。他のファイルの中身は検査しない |

エラーにするときの対処は、controlの既定ブランチに、PRで`.devcontainer/devcontainer.json`を足すことである。文言はエラーの一覧の節を見る。

### ホストのgitの実行の仕方

| 規則 | 内容 |
| --- | --- |
| 相手 | controlのコピーだけ。`--git-dir=<controlのコピー>`で直接指す。探索と`-C`は使わない。workspaceのディレクトリの中ではgitを打たない |
| 環境変数 | 開始時に`GIT_`で始まる環境変数をすべて落とす。必要なものは下の表のとおり自分で置く |
| cwd | gitを打つ前に`$WD_ROOT/controls/`に固定する |
| バージョン | ホストのgitは2.32以上。`GIT_CONFIG_COUNT`と`GIT_CONFIG_GLOBAL`を受け取るためである。`up`と`up --check`が前提検査で確かめる。ADR-0032 |
| hook | controlのコピーにhookを置かない |
| プロンプト | github-app型は`GIT_TERMINAL_PROMPT=0`を置き、gitが入力を求める場面ではgitを失敗させる。github-user型は問いを抑えず、sshやhttpsの問いをそのまま通す。無人のホストで使うのはgithub-app型である |

### 資格情報

fetchの資格情報は、その`up`で選んだ名義から決める。名義は`--identity`があればその値、無ければ記録の値である。github-app型では、前提検査の試し発行で得たトークンをそのままfetchに使う。ADR-0031。名義台帳にそのキーがあることの検査は、実体化済みの経路でもfetchの前に行う。

| 名義の型 | gitに渡す環境変数 |
| --- | --- |
| github-app | `GIT_CONFIG_GLOBAL=/dev/null`で`~/.gitconfig`を読まない。`GIT_CONFIG_COUNT`と`GIT_CONFIG_KEY_<n>`と`GIT_CONFIG_VALUE_<n>`で、`credential.helper`にその名義のトークンを返すhelperを、`url.https://github.com/.insteadOf`に`git@github.com:`を置く。controlのURLの`<host>`は`github.com`だけである。トークンは発行ソケット`$XDG_RUNTIME_DIR/wd/token.sock`に名義台帳のキーとcontrolの`<repo>`を渡して得る |
| github-user | `~/.gitconfig`をそのまま効かせる。ホストの人のgitとsshの資格情報のまま |

github-app型のhelperの実体は実装で決める。要件は、トークンをディスクに書かないことと、`~/.gitconfig`を読まないことの2つである。`insteadOf`は転送のURLだけを書き換える。controlのコピーの`remote.origin.url`は変わらない。

### controlのコピーの後始末

- `up`がエラーになったときにcontrolのコピーを消すかはupの手順の節の`up`がエラーになったときに消すものを見る。
- workspaceをホストから消してもcontrolのコピーは残る。次の`up <URL>`が消して作り直す。workspaceをホストから消すの節を見る。

### 使われていないcontrolのコピー

使われていないcontrolのコピーとは、どのworkspaceの記録も指していないcontrolのコピーである。途中で強制終了された`up`が残すものと、人がworkspaceのディレクトリを消した後に残るものがある。消すコマンドは足さない。

| 場合 | 消し方 |
| --- | --- |
| 同じURLをまた`up`する | `up`が消して作り直す |
| 二度と`up`しない | `$WD_ROOT/controls/<host>/<owner>/<repo>.git`を手で消す。手順はrunbookにある。`controls/`はホスト所有で、コンテナ由来のものは無いので、手で消しても何も実行されない |

### controlのコピーから読む項目

| 項目 | 読み方 |
| --- | --- |
| controlのURL | `git --git-dir=<controlのコピー> config remote.origin.url` |
| 最後にfetchした時刻 | `<controlのコピー>/FETCH_HEAD`のmtime。0バイトならその時刻のfetchは失敗。無ければ未fetch |
| workspace.yaml | 上の読み出しの表 |
| `.devcontainer/` | 上の`.devcontainer/`の読み出しの表 |

表示の仕方はlsの節を見る。

## 呼び名

呼び名は、そのホストの`$WD_ROOT`の中だけでworkspaceを指す名前で、`$WD_ROOT/workspaces/<呼び名>/`のディレクトリ名である。呼び名は`name`から導く値で、`--name`は導いた値を別の名前に替えるためのフラグである。

| 現れる場所 | 使う名前 |
| --- | --- |
| `$WD_ROOT/workspaces/<呼び名>/` | 呼び名 |
| compose projectの名前`wd-<呼び名>`と、そこから決まるコンテナの名前 | 呼び名 |
| wdの引数 | 呼び名 |
| コンテナの中のパス`/workspaces/<name>` | `name` |
| コンテナに渡す`WD_WORKSPACE` | `name` |
| リモートに出るものすべて。ブランチ名、commit、退避先 | `name` |

### 名前の書式

名前は`^[a-z][a-z0-9]*(-[a-z0-9]+)*$`に一致し、2文字以上30文字以下である。予約語は無い。次の名前はすべて、この書式に従う。

| 名前 | 検査する場面 |
| --- | --- |
| workspace.yamlの`name` | `validate`と、記録を読むたび |
| 呼び名 | 引数を受けたとき、`--name`の値、`$WD_ROOT/workspaces/`の列挙 |
| instance名 | `open`と`close`の引数、`instances/`の列挙 |
| 名義台帳のキー | `--identity`の値、名義台帳を読むとき、記録を読むたび |
| repos[]の`name` | `validate`と、記録を読むたび |

### 決め方

既定はworkspace.yamlの`name`である。その名前が別のURLのworkspaceで使用済みのときだけ、最初の実体化で`--name <呼び名>`を付ける。

| 未実体化のURLの`up`での条件 | 呼び名 |
| --- | --- |
| `--name`がある | その値 |
| `--name`が無い | workspace.yamlの`name` |
| `$WD_ROOT/workspaces/<呼び名>/`が別のURLのworkspaceとして既にある | エラーにし、`--name`を案内する |

記録の無いディレクトリは手順1の走査でエラーになるので、呼び名の決定には来ない。upの手順の節を見る。

`--name`を受けるのは`up`だけで、URLで指すときにだけ付けられる。呼び名で指すときに付いていればエラーにする。実体化済みのURLに、その呼び名と同じ値の`--name`が付いていれば通り、別の値なら「`<呼び名>`として実体化済み」というエラーにする。

### 同じURLは1つの`$WD_ROOT`に1つ

同じURLを1つの`$WD_ROOT`の中で2つ実体化しない。実体化済みかどうかは、`$WD_ROOT/workspaces/`の直下の各ディレクトリの記録にあるcontrolの識別子で判定する。controlのコピーの有無では判定しない。別々のcontrolが同じ`name`を名乗るときは、2つ目を`--name`で別の呼び名にして実体化し、両方のコンテナが同時に動く。呼び名はリモートに現れない。

### 指し方

| 引数 | 判定 |
| --- | --- |
| URLの2つの書式のどちらかに合う | URL。受けるのは`up`だけ |
| 名前の書式に合う | 呼び名。`up`・`open`・`close`・`down`・`ls <呼び名>`が受ける |
| どちらにも合わない | 引数を示して「URLの2つの書式にも呼び名にも合わない」というエラーにする |

最初の1回だけURLで指し、2回目からは呼び名で指す。呼び名だけを受けるコマンドにURLを渡すと「呼び名で指す」というエラーにする。

### `name`との関係

実体化の後にworkspace.yamlの`name`が変わると、記録の`name`と両方の値を表示してエラーにする。呼び名は変わらない。名前を変えたworkspaceは別のworkspaceとして扱い、対処はupの手順の節の手順5を見る。

### compose projectの名前

compose projectの名前は`wd-<呼び名>`で、生成composeの`name:`に書く。別の場所のworkspace(以前のwdや、別の`$WD_ROOT`で作ったもの)に同じ呼び名があるとproject名が同じになるので、`up`・`down`・`open`・`close`・`ls`はラベルで自分のものかを確かめ、別の場所のworkspaceは触らない。照合の規則は生成物の記録項目の節の自分のrootの照合を見る。

## workspace.yaml

workspace.yamlはworkspaceの定義の1つで、もう1つはcontrolの`.devcontainer/`である。`.devcontainer/`の扱いは生成物の節を見る。workspace.yamlはcontrolリポの直下に1つだけ置き、ファイル名は`workspace.yaml`とする。git管理し、変更はcontrolへのPRのマージで承認される。wdが適用するのは、controlのコピーをfetchした直後のoriginの既定ブランチの先頭にあるものだけである。読む経路とエラーはupの手順の節を見る。

作るのも変えるのも`wd set`で行う。手で書いたファイルも受け付ける。書式は、受け付けるYAMLの書式の小節を見る。名義はworkspace.yamlに書かない。名義と資格情報の節を見る。

### キー表

4つのキーがすべて必須で、既定値は無い。表に無いキーがあればvalidateを通らない。`identity`、`features`、`image`はキーではなく、あれば表に無いキーとしてエラーにする。開発コンテナのimageとツールはworkspace.yamlに書かず、controlの`.devcontainer/`で定める。生成物の節を見る。

| キー | 意味 | 値の書式 |
| --- | --- | --- |
| `name` | workspaceの名前。コンテナの中のパス`/workspaces/<name>`、環境変数`WD_WORKSPACE`の値、呼び名の既定になる。リモートに出る名前はすべてこの値である | 名前の書式 |
| `control` | controlであるリポ。repos[]の要素の`name`で指す。コンテナの中ではcontrolも部品と同じ構造で、違いはADRと退避を書く先になることだけである | 名前の書式。repos[]のいずれかの`name`と一致する |
| `agent` | コーディングエージェント。生成器がfeatureを導く元になる | agentの語 |
| `repos` | 扱うリポの一覧。controlも部品もここに書く。要素は1つ以上 | 要素の表を見る |

repos[]の要素。3つのキーがすべて必須で、既定値は無い。

| キー | 意味 | 値の書式 |
| --- | --- | --- |
| `name` | リポの名前。コンテナの中の共有bare`repos/<name>.git`とworktree`repos/<name>/`のパス、instance.lockの`refs:`と`sha:`のキー、生成物の記録にあるリポ名の一覧の要素になる | 名前の書式。repos[]の中で一意 |
| `url` | originのURL | URLの2つの書式のどちらか。URLから導く識別子がrepos[]の中で一意 |
| `default_ref` | instanceのworktreeの基点にするブランチ。使い方はinstanceの名前とブランチの節を見る | `branch:<ブランチ名>` |

### 値の書式の表

書式の正はこの表である。検査の規則はwdの実行ファイルが持つ。

| 書式の名前 | 書式 |
| --- | --- |
| 名前の書式 | 呼び名の節の名前の書式の小節 |
| agentの語 | wdの実行ファイルが持つ一覧の語のどれか。今は`claude`だけ。下のagentの語とfeatureの対応の小節 |
| URLの2つの書式 | 下のURLの2つの書式の小節 |
| ブランチ名 | 下のブランチ名の小節 |

### agentの語とfeatureの対応

対応表はfeatureとバージョンの節の`agent:`の対応表を見る。対応表はwdの実行ファイルが持ち、バージョンはwdのリリースが決める。バージョンはfeatureとバージョンの節を見る。一覧に無い値は、その値と許す語を示してエラーにする。新しいエージェントを足すにはwdのリリースが要る。workspace.yamlからfeatureの参照を直接書く手段は無い。

### URLの2つの書式

`url`の値の書式。GitHubが画面で示す2つの書式だけを受ける。`git@`の`git`は固定で、他の利用者名は受けない。hostは`github.com`だけである。`https://`の後か`git@`の後が`github.com`以外のhostなら、validateは「validateを通らない」というエラーにし、そのhostを示す。

| 種類 | 書式 |
| --- | --- |
| https形式 | `https://github.com/<owner>/<repo>[.git]` |
| git@形式 | `git@github.com:<owner>/<repo>[.git]` |

| 成分 | 書式 |
| --- | --- |
| `<owner>` | `[A-Za-z0-9_][A-Za-z0-9._-]*`。`..`を含まない |
| `<repo>` | `<owner>`と同じ書式。末尾の`.git`を除いた後も同じ書式を満たす |

受け付けない書式。どれも値を示してエラーにする。

| 受け付けない書式 | 例 |
| --- | --- |
| `github.com`以外のhost | `https://gitlab.com/o/r`、`git@ghe.example.com:o/r`。値ではなくhostを示す |
| 利用者名の埋め込み | `https://me@github.com/o/r`、`me@github.com:o/r` |
| port | `https://github.com:443/o/r` |
| query、fragment | `https://github.com/o/r?x=1`、`https://github.com/o/r#x` |
| `ssh://` | `ssh://git@github.com/o/r.git` |
| スキームが無いもの | `github.com/o/r` |
| ローカルパス | `/`か`.`で始まるもの。`/srv/r.git`、`./r`、`../r` |
| `file://` | `file:///srv/r.git` |
| `..`を含む成分 | `https://github.com/o/../r` |
| `-`で始まる成分 | `https://github.com/-o/r` |
| `.git`を除くと`<repo>`が空になるもの | `https://github.com/o/.git` |

末尾の`.git`は有っても無くても同じリポである。識別子の導出はcontrolのコピーの節の置き場と識別子を見る。`insteadOf`とcredential helperが応えるhostも`github.com`だけで、repos[]の`url`のhostと一致する。

### ブランチ名

`default_ref`の値は`branch:<ブランチ名>`の書式だけである。`tag:`、`pr:`、`sha:`は受けない。`<ブランチ名>`は1文字以上で、次の表のどれにも該当しない。検査は文字列だけで行い、gitを呼ばない。日本語は通る。

| 拒むもの |
| --- |
| `/`で区切った成分が`.`で始まる |
| `/`で区切った成分が`.lock`で終わる |
| `..`を含む |
| ASCIIの制御文字、つまり0x1F以下と0x7F、を含む |
| 空白、`~`、`^`、`:`、`?`、`*`、`[`、`\`のどれかを含む |
| `@{`を含む |
| `@`の1文字だけ |
| `/`で始まる、`/`で終わる、`//`を含む |
| `.`で終わる |
| `-`で始まる |
| `HEAD` |

### 受け付けるYAMLの書式

workspace.yamlは、YAML 1.2の文書を1つだけ受け付ける。名義台帳、`config.yaml`、`internal open`が書き出すinstance.lockも同じである。ホスト、コンテナ、CIのwdは同じパーサを使う。受け付けないときはエラーにし、行番号と列番号と理由を示す。ファイルが1 MiBを超えるときは、行番号と列番号の代わりにファイルの大きさを示す。

文字コードはUTF-8である。先頭のBOM、引用符、flow style、block scalar、コメント、CRLFの改行は、YAMLの仕様どおりに読む。キーの順は問わない。コメントと空行だけで文書が無いファイルは、空のmappingとして読む。

エラーにするもの。

| エラーにするもの | 例 |
| --- | --- |
| UTF-8として読めない | UTF-16やShift_JISで書いたファイル |
| YAMLとして読めない | 字下げの不一致、閉じていない引用符、タブによる字下げ |
| 2つ目の文書 | `---`の行で区切った2つ目の文書 |
| anchorとalias | `&a`、`*a` |
| YAML 1.2のcore schemaに無いtag | `!x`、`!!binary` |
| 重複キー | 同じmappingに同じキーが2回ある |
| 上限を超える | ファイルが1 MiBを超える。mappingとsequenceの入れ子が、最上位のmappingを1段目と数えて8段を超える |
| 型の不一致 | 下の型の表を見る |

`<<`は、YAML 1.2のcore schemaにmerge keyが無いので、ほかのキーと同じく、その名前のキーとして読む。

YAML 1.2のcore schemaのtag（`!!str`、`!!int`、`!!float`、`!!bool`、`!!null`、`!!map`、`!!seq`）は、YAMLの仕様どおりにその型の値として読み、下の型の規則を適用する。たとえば`!!str true`は文字列の`true`で、文字列を取るキーに書いてよい。`!!int 5`を文字列を取るキーに書けば、型の不一致である。

型。整数を取るのは、名義台帳の`app_id`と`installation_id`、instance.lockの`port_base`の値である。mappingやsequenceを取るキーは各キー表に示す。mappingのキーと、整数を取る値を除く値は、すべて文字列である。

| 型 | 規則 |
| --- | --- |
| 文字列 | plain scalar、つまり引用符もblock scalarも使わない値のうち、YAML 1.2のcore schemaで文字列以外と解釈されるものはエラーにし、引用符で囲むようメッセージで促す。たとえば`true`、`False`、`null`、`~`、`010`、`1e3`、`0x1F`、`.inf`が該当する。`yes`、`on`、`2026-09-30T12:34:56Z`は文字列として受け付ける。mappingのキーにも同じ規則を適用するので、`true`や`null`という名前をキーにするときも引用符で囲む |
| 整数 | YAMLの整数として書く。`0x1F`や`+5`のような表記も、YAMLの仕様どおりに同じ数として読む。引用符で囲んだ値も、囲まないときと同じ数として読む |
| 共通 | `name:`のように`:`の後に値が無いキーはエラーにする |

`set`の出力の例。validateが受け付ける書式でもある。

```yaml
name: autopilot
control: sandbox
agent: claude
repos:
  - name: sandbox
    url: git@github.com:shokkunrf/autopilot-sandbox.git
    default_ref: branch:develop
  - name: wd
    url: git@github.com:shokkunrf/wd.git
    default_ref: branch:develop
```

## validate

`wd validate [<パス>]`。`<パス>`が無ければ今いるディレクトリの`workspace.yaml`を読む。

workspace.yamlを検査する。ファイルだけを読み、何も書かない。ホスト、コンテナ、CIのどこでも同じに動く。`$WD_ROOT`も`~/.config/wd/`も読まず、git、docker、ネットワークのどれも使わない。対象はworkspace.yamlだけで、instance.lockは対象にしない。controlの`.devcontainer/`の検査は`up`が手順3と手順4で行い、`validate`は行わない。

`set`は書く前に、`up`は手順4で、controlのCIはマージの前に、同じ検査を呼ぶ。

### 検査項目

| 順 | 項目 | 示すもの |
| --- | --- | --- |
| 1 | パスが読める通常ファイルである | パスを表示する |
| 2 | 受け付けるYAMLの書式に合う | 行番号と列番号と理由を示す |
| 3 | キー表に無いキーが無い。repos[]の要素も同じ | キーを示す。`identity`、`features`、`image`もここでエラーになる |
| 4 | キー表のキーがすべてある。repos[]の各要素も同じ | 欠けたキーを示す |
| 5 | 各値が値の書式の表に合う | キーと理由 |
| 6 | `control`の値と一致する`name`の要素がrepos[]にある | `control`の値と、存在する`name`の一覧 |
| 7 | repos[]の`name`が一意である | 重なる値 |
| 8 | repos[]の`url`から導く識別子が一意である | 重なる識別子と、そのURL |
| 9 | repos[]が空でない | repos[]が空 |

1と2は最初の1件でエラーになる。3から9は全件を集めてから、欠けたキーと不正な値の一覧として1行に1件、標準エラーに出し、終了コード1で終了する。1件は行番号と列番号、キーの名前、理由で、repos[]の要素は`name`で指す。欠けたキーの行番号と列番号は、そのキーを書くべきmappingの位置である。通れば何も出さず終了コード0で終わる。

### 検査規則の置き場

規則はwdの実行ファイルの中にあり、正はこの仕様書のキー表と値の書式の表である。Releaseの配布物にJSON Schemaのファイルは置かない。名義台帳の書式と値の検査も同じくwdの実行ファイルが持つ。ホストとコンテナのwdは同じバージョンなので規則は一致する。エディタの補完のためのSchemaは無い。

### CI

controlのCIは、PRごとにリポの直下で`wd validate workspace.yaml`を回す。CIが使うwdのバージョンは、そのworkspaceを動かすホストのwdと同じバージョンにする。CIへのwdのインストールの経路は未決。shokkunrf/autopilot-sandbox#63で決める。

## set

`wd set <キー>=<値> … [--file <パス>]`

workspace.yamlを引数で作り、変える。対話は無い。commitもpushもしない。gitを呼ばない。ホストでもコンテナでも同じ規則で動く。

### キー

ドット区切りで書く。

| キー | 意味 |
| --- | --- |
| `name`、`control`、`agent` | 最上位のキー |
| `repos.<name>.url`、`repos.<name>.default_ref` | repos[]のうち`name`が`<name>`の要素のキー。要素が無ければ、`name`が`<name>`の要素を足してから適用する |
| `repos.<name>=` | 値を空にすると、その要素を消す |

`<キー>=<値>`は最初の`=`で分ける。`<値>`は空白を含まない。`repos.<name>`の`<name>`は名前の書式に合うかを検査する。値を空にできるのは`repos.<name>=`だけである。同じキーへの代入が2つあればエラーにする。代入が1つも無ければエラーにする。

### `set`の規則

| 順 | 動き |
| --- | --- |
| 1 | 書く先を決める。書く先の小節 |
| 2 | 書く先にファイルがあれば、受け付けるYAMLの書式で読む。書式に合わなければ、行番号と列番号と理由を示してエラーにする。無ければ空から始める |
| 3 | 代入を指定した順に適用する |
| 4 | 結果にvalidateと同じ検査を行う。通らなければ何も書かず、欠けたキーと不正な値の一覧を標準エラーに出して終了コード1で終了する。新規作成は必須キーを1回で全部与えたときだけ通る |
| 5 | `set`の出力の書式で書く |
| 6 | 作成したか更新したかと書いたパスを、`作成 <パス>`か`更新 <パス>`の書式で標準出力に表示し、終了コード0で終わる |

### `set`の出力の書式

`set`がファイルを書き出すときの書式である。受け付けるYAMLの書式のうち、次の書式だけを使う。mappingとsequenceはblock styleで書き、flow styleもblock scalarも使わない。字下げは半角空白2つで、sequenceの`- `は親のキーより1段深く字下げする。改行はLFで、最後の行もLFで終える。コメントと空行は書かない。最上位のキーはキー表の順に、repos[]の各要素のキーは要素の表の順に並べる。キーと値は引用符を付けずに書き、引用符が無いと同じ文字列や数として読めないものだけを`"`で囲む。囲むときは、`"`と`\`の前に`\`を置く。repos[]の要素は読んだファイルの順を保ち、追加した要素は末尾に置く。読んだファイルにあったコメント、空行、引用符の付け方は保持しない。

### 書く先

| 場所 | `--file`あり | `--file`なし |
| --- | --- | --- |
| ホスト | そのパス | 今いるディレクトリの`workspace.yaml` |
| コンテナ | そのパス | instanceのcontrolのworktreeの直下の`workspace.yaml`。導き方は下 |

場所の判定は実行場所の節を見る。

ホストの検査。

- `$WD_ROOT`を配置の節の規則で解決する。解決できたときは、rootとその祖先に`.git`があればエラーにする規則も同じく適用する。
- 書く先が文字列のままかrealpathで`$WD_ROOT`の配下、`$WD_ROOT`自身を含む、なら「コンテナ内で打つ」というエラーにする。
- `config.yaml`の`root:`も環境変数`WD_ROOT`も無く`$WD_ROOT`が解決できないときは、この検査だけを飛ばして書く。
- cwdの判定にgitを使わない。cwdやその祖先に`.git`があっても動きは変わらない。

コンテナの書く先の導き方。

| 順 | 動き |
| --- | --- |
| 1 | cwdのパスが`/workspaces/$WD_WORKSPACE/instances/<instance>/`で始まるか、`/workspaces/$WD_WORKSPACE/instances/<instance>`そのものであることを確かめる。`<instance>`は名前の書式に合うかを検査する。合わなければ「instanceの中で打つ」というエラーにする |
| 2 | `/workspaces/$WD_WORKSPACE/.wd/workspace.yaml`を受け付けるYAMLの書式で読み、`control:`の値をリポ名として取る。名前の書式に合うかを検査する |
| 3 | 書く先は`/workspaces/$WD_WORKSPACE/instances/<instance>/repos/<リポ名>/workspace.yaml` |

`--file`はコンテナでも受ける。agentは自分が書けるどのパスにもworkspace.yamlを書けるが、適用されるのはcontrolのoriginの既定ブランチにマージされたものだけである。

どちらの場所でも、書く先がsymlinkであるか、書く先の親ディレクトリがsymlinkであるか、親ディレクトリが無ければ、書かずにエラーにする。

## 名義と資格情報

### 名義台帳

置き場は`~/.config/wd/identities.yaml`である。人が置き、wdは消さない。雛形は`wd init`が書く。initの節を見る。読むのはホストのwdと発行サービスだけで、コンテナの中のwdは読まない。置き場を環境変数で上書きする手段を持つかは未決。#14で決める。

書式は受け付けるYAMLの書式である。最上位のキーは`identities`だけで、その下に名義のキーごとのmappingが並ぶ。名義のキーは名前の書式に従う。`identities`が無いファイルは、エントリの無い台帳として扱う。

```yaml
identities:
  bot:
    type: github-app
    app_id: 123456
    installation_id: 7890123
    pem: /home/me/.config/wd/bot.pem
    login: bot[bot]
    email: 234567+bot[bot]@users.noreply.github.com
  me:
    type: github-user
    login: me
    email: me@example.com
```

エントリのキー表。表に無いキーがあればエラーにする。

| キー | github-app型 | github-user型 | 意味 | 値の書式 |
| --- | --- | --- | --- | --- |
| `type` | 必須 | 必須 | 型 | `github-app`か`github-user` |
| `login` | 必須 | 必須 | GitHubのログイン名。commitのauthorとcommitterの名前になる | `[A-Za-z0-9]([A-Za-z0-9-]*[A-Za-z0-9])?(\[bot\])?` |
| `email` | 必須 | 必須 | commitのauthorとcommitterのメールアドレス | `<local>@<host>`。`<local>`は`[A-Za-z0-9._+\[\]-]+`。`<host>`は`[A-Za-z0-9]([A-Za-z0-9.-]*[A-Za-z0-9])?`で`..`を含まない |
| `app_id` | 必須 | 無し | GitHub AppのID | 1以上の整数 |
| `installation_id` | 必須 | 無し | GitHub AppのinstallationのID | 1以上の整数 |
| `pem` | 必須 | 無し | Appの秘密鍵のファイルの絶対パス。人が置き、権限は600 | `/`で始まる |

github-user型のエントリがトークンの出どころをどう持つかは未決。#26で決める。

`up`は名義台帳を読むたびに、ファイル全体が受け付けるYAMLの書式に合うこと、選んだキーのエントリがあること、そのエントリの型のキーが揃い値が書式に合うことを確かめ、合わなければ、その箇所を示してエラーにする。選んでいないエントリは、受け付けるYAMLの書式に合うことと、値が文字列か整数かだけを検査する。`type`の値、表に無いキー、キーが揃うこと、値の書式は検査しない。

### 名義の選び方

どの名義で動くかは、workspaceを実体化するホストで操作者が選ぶ。workspace.yamlでは宣言しない。

| 場面 | 規則 |
| --- | --- |
| 最初の実体化 | `wd up <URL> --identity <キー>`で名義台帳のキーを1つ渡す。値は名前の書式に合うかを検査する。無ければcontrolのコピーを作る前にエラーにする |
| 記録 | 選んだキーを生成物に記録する。記録の項目は生成物の記録項目の節を見る |
| 以後の`up` | 記録を読む。`--identity`は要らない |
| 名義の変更 | `wd up <呼び名> --identity <別のキー>`。引数が記録に勝ち、記録を書き換える。コンテナは1名義で動くので作り直しになる。案内はupの手順の節の名義の選び直しを見る |
| 既定 | 無い。記録も引数も無ければエラーにする |
| キーが名義台帳に無い | エラーにする |
| workspace.yamlに`identity`がある | validateを通らない |
| `ls` | 記録の名義を表示し、存在するコンテナの作成時の名義と違えば再作成待ちと添える。lsの節を見る |

複数のマシンが共通の名義を持つ保証は無い。同じworkspaceでもマシンごとに違う名義を選べ、成果物にマシンによって違う名義が現れうる。github-user型を選んだworkspaceでは成果物に開発者の名義が現れる。どちらも操作者の選択の結果で、wdは拒まない。

名義台帳から生成composeの`environment:`にコピーする値は生成物の節の環境変数の表を見る。

### 資格情報の経路

秘密はホストから出さない。コンテナに渡すのは発行を頼む能力だけである。github-app型でもgithub-user型でも同じ経路で、型による分岐は発行サービスの中に閉じる。

| 要素 | 内容 |
| --- | --- |
| 発行サービス | ホストのsystemd userのunit。ソケットは`$XDG_RUNTIME_DIR/wd/token.sock`。要求と応答の書式は発行サービスが返すものの小節を見る。Appの秘密鍵を読むのはこのサービスだけで、鍵はコンテナに入らない |
| bind | 生成composeが発行ソケットをファイル単位で、生成時の絶対パスからコンテナの`/wd/token.sock`へbindする。生成物の節を見る |
| コンテナの中で発行を頼むもの | credential helperの`/usr/local/wd/wd internal credential`と、`gh`のshimの`/usr/local/wd/gh`。実行ファイルとshimは、wdのfeatureが入れる。`WD_IDENTITY`のキーと`WD_TOKEN_REPOS`の一覧を添えてソケットに発行を頼む。動きはfeatureとバージョンの節の`gh`のshimとcredential helperを見る |
| gitの環境変数 | credential helperの登録と、git@形式のURLをhttps形式に書き換える`insteadOf`を、型を問わず生成composeの`environment:`に`GIT_CONFIG_*`で置く。生成物の節を見る。helperはhttpsにだけ応える |
| 無いもの | SSH agentのソケットのbindは無い。セッション起動時の資格情報の注入も無い。SSHの鍵はコンテナに入らない |
| 生存の検査 | `up`の前提検査が、型を問わず発行ソケットに1回発行を試す。稼働中のコンテナから見てソケットが無効になったことは、`internal up`と`internal check`がコンテナの中から接続を試して検知する。upの手順の節を見る |

ホストがcontrolのコピーをfetchするときの資格情報も選んだ名義から決める。controlのコピーの節を見る。

### 発行サービスが返すもの

要求はソケットへの1行`token <名義台帳のキー> [<repo>…]`、応答は1行で`ok <トークン> <期限>`か`err <理由>`である。型を問わず同じ書式で、名前は返さない。名前は名義台帳の`login`と`email`から生成物に書く。

| 型 | 返すもの | トークンの範囲 |
| --- | --- | --- |
| github-app | そのAppのinstallation tokenと期限 | 要求の`<repo>`に限定する。コンテナからは`WD_TOKEN_REPOS`の一覧を渡す。1時間で失効する |
| github-user | その開発者のトークンと期限 | 開発者のトークンの範囲そのまま。範囲を限定できず、要求の`<repo>`は無視する |

`<repo>`の限定はinstallationの範囲の中で効く。owner違いのリポの扱いは未決。shokkunrf/autopilot-sandbox#26で決める。github-user型でのトークンの出どころは未決。#26で決める。

## コマンド表

コマンドは8つ。名詞のworkspaceやinstanceはコマンド名に出さず、動詞と引数だけで書く。workspaceをホストから消すコマンドは無い。workspaceをホストから消すの節を見る。

| コマンド | 引数 | フラグ | 実行場所 | 説明 |
| --- | --- | --- | --- | --- |
| `init` | なし | `--root <dir>` | ホスト | `$WD_ROOT`と`controls/`と`workspaces/`を作り、`~/.config/wd/config.yaml`に`root:`を書き、名義台帳の雛形を作る |
| `set` | `<key>=<value> …` | `--file <path>` | どこでも | workspace.yamlを引数で作る、変える。書く先はsetの節を見る |
| `validate` | `[<パス>]` | なし | どこでも | workspace.yamlをキー表と値の書式の表で検査する。何も書かない。省略時は今いるディレクトリの`workspace.yaml` |
| `up` | `<URL \| 呼び名>` | `--name <呼び名>`、`--identity <キー>`、`--check` | ホスト | workspaceをホストに実体化し、生成物を揃え、コンテナを起動し、コンテナの中の実体を揃える |
| `down` | `<呼び名>` | `--force` | ホスト | 消す前にdirtyと未pushの一覧を表示し、コンテナとネットワークを消す。生成物とcontrolのコピーとworkspaceのディレクトリは残す |
| `ls` | `[<呼び名>]` | なし | ホスト | workspaceの一覧。呼び名を与えるとそのinstanceの一覧。列はlsの節を見る |
| `open` | `<呼び名> <instance名 \| repo#N …>` | なし | ホスト | instanceを作り、セッションを開く。既存なら開き直す。引数の書式はopenの節、名前の導出はinstanceの名前とブランチの節を見る |
| `close` | `<呼び名> <instance名>` | `--force` | ホスト | セッションを終え、退避し、instanceを消す |

- `wd --version`は、実行ファイルに埋め込んだ自分のバージョンを出す。バージョンの対応と未公開の検出の節を見る。

### 引数がURLか呼び名かの判定

workspaceは、最初の1回だけURLで指し、2回目からは呼び名で指す。引数がURLか呼び名かの判定は呼び名の節の指し方を見る。

- URLを受けるのは`up`だけである。`down`・`ls <呼び名>`・`open`・`close`は呼び名だけを受け、URLを渡されたら「呼び名で指す」というエラーにする。
- `--name`と`--identity`を受けるのも`up`だけである。
- `--name`はURLで指すときにだけ付ける。呼び名で指すときに付いていればエラーにする。値は名前の書式に合うかを検査する。
- `--identity`は最初の実体化では必須である。以後は名義を変えるときに、URLでも呼び名でも付けられる。値は名前の書式に合うかを検査する。

終了コードと出力先は終了コードと出力の節を見る。

## 実行場所

| 群 | コマンド | 動く場所 |
| --- | --- | --- |
| ホスト専用 | `init`・`up`・`down`・`ls`・`open`・`close` | ホストだけ |
| どこでも | `set`・`validate` | ホストでもコンテナの中でも |
| コンテナ内部 | `wd internal <verb>` | コンテナの中だけ。隠しコマンド |

- 場所の判定は環境変数`WD_WORKSPACE`の有無だけで行う。あればコンテナの中、無ければホストである。
- `WD_WORKSPACE`は場所の判定にだけ使い、信頼の判定には使わない。値は名前の書式に合うかを検査し、合わなければエラーにする。
- `WD_WORKSPACE`は生成composeの`environment:`がコンテナに渡す。ホストは`WD_WORKSPACE`をexportしない。
- ホスト専用のコマンドをコンテナの中で打つと、コマンド名を示して「ホストで実行する」というエラーにする。`wd internal`をホストで打つと、動詞を示してエラーにする。
- `wd internal`の基準のディレクトリは`/workspaces/$WD_WORKSPACE`に固定する。`$WD_ROOT`と`~/.config/wd/`を読まない。
- コンテナの中の`set`と、`internal up`を除く`wd internal`の各動詞は、controlのリポ名を`/workspaces/$WD_WORKSPACE/.wd/workspace.yaml`の`control:`から取る。`internal up`は引数で受け、コンテナの中のwdの節の`internal up`の手順12でこのファイルをコピーする。
- ホスト専用のコマンドとホストの`set`は、開始時にrootを解決する。解決の規則と、rootかその祖先に`.git`があるときの拒みは、配置の節を見る。`validate`はrootを使わない。ホストの`set`はrootが解決できないときも書ける。setの節を見る。
- ホストが`wd internal`を呼ぶときの呼び方はコンテナの中のwdの節を見る。
- `--help`は「ホスト」「どこでも」の2節で、`internal`は載せない。
- `wd internal`の動詞は`up`・`check`・`ref`・`open`・`close`である。`ls`の動詞は無く、`down`のgit部分は`check`である。

## upの手順

`wd up <URL | 呼び名> [--name <呼び名>] [--identity <キー>] [--check]`。手順は12で、順に行う。どこかでエラーになれば終了コード1で終わる。手順の番号は他の節からも指す。

### 2つの入口

| 引数 | 状態 | 扱い |
| --- | --- | --- |
| URL | 未実体化 | 最初の実体化。`--identity`が必須。`--name`は任意 |
| URL | 実体化済み | その呼び名の`up`として続ける。`--name`が付いていて記録の呼び名と違えば「`<呼び名>`として実体化済み」というエラーにする |
| 呼び名 | 実体化済み | 記録を読んで続ける。`--name`が付いていればエラーにする |
| 呼び名 | ディレクトリが無い | 「実体化されていない。先に`wd up <URL> --identity <キー>`」というエラーにする |
| 呼び名 | ディレクトリはあるが記録が無いか検査を通らない | 「記録なし」というエラーにし、`down`してからディレクトリを手で消し、`up <URL>`で作り直すことを案内する |
| 呼び名 | 記録の識別子が指すcontrolのコピーが無い | 「controlのコピーが無い。URLで指し直す」というエラーにする |

実体化済みかどうかは、記録のcontrolの識別子で判定する。controlのコピーの有無では判定しない。URLの入口で実体化済みかつcontrolのコピーが無いときは、そのURLでcontrolのコピーを作り直す。

### 手順

1. 入口の判定と前提検査。
   - 引数がURLのとき。`$WD_ROOT/workspaces/`直下の各ディレクトリの記録を読み、controlの識別子が引数のURLの識別子と一致するものがあるかで実体化済みを判定する。走査で、読めないディレクトリ、記録が無いか検査を通らないディレクトリ、書式に合わない名前、のどれかがあれば、その名前を表示してエラーにする。記録が読めないディレクトリには`down`してからディレクトリを手で消して`up <URL>`で作り直すことを案内し、書式に合わない名前には手で消すことを案内する。未実体化で`--identity`が無ければ「`--identity`が要る」というエラーにする。
   - 引数が呼び名のとき。`$WD_ROOT/workspaces/<呼び名>/.devcontainer/`の記録からcontrolの識別子を読む。無い場合のエラーは上の表のとおり。
   - 記録の読み方と、読むたびに行う検査は、生成物の記録項目の節とホストが読むパスの一覧と検証の節を見る。
   - 名義を決める。`--identity`があればその値、無ければ記録の名義台帳のキー。どちらも無ければエラーにする。
   - 前提検査を行う。項目と順序は前提検査の節を見る。全件を集めてから、欠けたものを示してエラーにする。controlのコピーを作る前、fetchする前に行う。
2. controlのコピーの作成とfetch。未実体化、または実体化済みでcontrolのコピーが無いとき、controlのコピーを作る。作り方はcontrolのコピーの節のcontrolのコピーの作り方を見る。続けてfetchとset-headを打つ。命令とエラーはcontrolのコピーの節のfetchのたびに行うことを、gitの打ち方はホストのgitの実行の仕方を、資格情報は資格情報を見る。資格情報は手順1で決めた名義から決め、github-app型のトークンはcontrolのURLの`<repo>`だけに限定して得る。
3. workspace.yamlと`.devcontainer/`の読み出し。命令とエラーはcontrolのコピーの節のworkspace.yamlの読み出しと`.devcontainer/`の読み出しを見る。最初に`origin/HEAD`が指すcommitのSHAを`git --git-dir=<controlのコピー> rev-parse origin/HEAD`で取る。workspace.yamlも`.devcontainer/`もこの`<SHA>`から読み、手順12に渡す。実体化済みのworkspaceが「`origin/HEAD`にworkspace.yamlが無い」というエラーになったときは、同期の節のcontrolのworkspace.yamlを消した後の閉じ方も案内する。
4. `validate`と、controlのdevcontainer.jsonの検査。`validate`は、キー表と値の書式の表の検査、`control:`の参照切れ、repos[]の`name`の重複、URLの識別子の重複、repos[]が空、を含む。通らなければ欠けたキーと不正な値の一覧を出してエラーにする。規則はvalidateの節とworkspace.yamlの節の値の書式の表を見る。`validate`を通ったら、controlのdevcontainer.jsonを検査し、生成の入力を組む。規則は生成物の節のcontrolのdevcontainer.jsonの検査を見る。通らなければ何も書かずにエラーにする。
5. 識別子と`name`の一致。
   - workspace.yamlの`control:`が指すrepos[]の`url`の識別子と、controlのコピーの識別子が一致することを検査する。違えば両方の識別子を表示してエラーにする。
   - 実体化済みなら、workspace.yamlの`name`が記録の`name`と一致することを検査する。違えば両方の値を表示してエラーにする。対処として2つを案内する。元の`name`に戻すPRをマージすること。同期の節のcontrolのworkspace.yamlを消した後の閉じ方と同じ手順で消してから`wd up <URL> --identity <キー>`で作り直すこと。名前を変えたworkspaceは別のworkspaceとして扱う。
6. 呼び名の決定。未実体化のときだけ行う。`--name`があればその値、無ければworkspace.yamlの`name`。`$WD_ROOT/workspaces/<呼び名>/`が既にあればエラーにする。手順1の走査により、あるとすれば別のURLのworkspaceなので、`--name`を案内する。
7. 同名projectのラベル照合。compose project `wd-<呼び名>`のコンテナ、停止中を含む、を列挙し、ラベル`com.docker.compose.project.working_dir`が`$WD_ROOT/workspaces/<呼び名>/.devcontainer`と一致することを確かめる。照合の規則は生成物の記録項目の節の自分のrootの照合を見る。一致しないコンテナがあれば「別の場所のworkspaceが同名で存在する」というエラーにする。呼び名が決まった直後、生成物を書く前に行うので、ここでエラーになってもworkspaceのディレクトリと生成物は残らない。
8. 名義の変更の判定。`--identity`の値が記録の名義台帳のキーと違えば、名義の変更として扱う。手順9で記録を書き換え、コンテナの`wd.identity`のラベルが新しい名義と違えば、手順10が再作成の案内を出してエラーにする。名義の選び直しの小節を見る。
9. 生成物の計算と書き込み。
   - 入力は生成物の節の入力の表のとおりである。今ある生成物から読むのは記録だけで、それ以外の内容は入力にしない。
   - 生成物は、compose.yamlとdevcontainer.jsonと、controlから写すファイルである。記録の5つのラベルはcompose.yamlが持つ。ハッシュの対象はこの全部とcontrolの`.devcontainer/devcontainer-lock.json`で、生成物の置き場の今のdevcontainer-lock.jsonとハッシュの行自体は除く。対象の並べ方は生成物の記録項目の節のハッシュを見る。ラベルのキー名も同じ節を見る。
   - 書く前に、workspaceのディレクトリ直下の想定外のエントリを名前で表示する。消さない。想定内はホストが読むパスの一覧と検証の節の一覧を見る。`.devcontainer/`が実ディレクトリでsymlinkでなく、配下が通常ファイルと実ディレクトリだけであることを、再帰して確かめ、違えば書かずにエラーにする。
   - 計算した生成物を今あるものと比べ、違うときだけ`$WD_ROOT/workspaces/<呼び名>/.devcontainer/`に書く。計算した生成物に無いファイルと、空になったディレクトリは消す。devcontainer-lock.jsonは比べない。手順7で自分のrootのコンテナが1つも無かったときだけ、devcontainer-lock.jsonをcontrolの`.devcontainer/devcontainer-lock.json`と同じ内容にする。controlに無ければ消す。コンテナがあるときは触らない。最初の実体化ではディレクトリを作って書く。
10. コンテナと生成物の不一致の判定。
    - 手順7を通ったコンテナ、停止中を含む、のハッシュのラベルと、手順9で計算した生成物のハッシュを比べる。同じなら手順11へ進む。コンテナの5つのラベルは、手順7で列挙するときに生成物の記録項目の節の読むたびの検査で確かめ、通らなければ「コンテナの記録が壊れている」というエラーにする。
    - 稼働中で違うとき。先に`wd internal check <外す予定のリポ名…>`を読むだけ実行する。外す予定のリポ名は、コンテナのラベルにある作成時のrepos[]の名前の一覧から、今の生成物のrepos[]の名前の一覧を引いてホストが導く。手順9が生成物を先に書き換えているので、今ある生成物を旧集合の出どころにしない。結果の読み方は「手順10の読み取り」の小節を見る。
    - 停止中で違うとき。「生成物と一致しない停止コンテナがある。`down`してから`up`」というエラーにする。
    - エラーにするときは、稼働中のコンテナへ入る手段として`wd open`と`devcontainer exec`のコマンド行を案内に添える。コンテナ由来の文字列の表示の書式は終了コードと出力の節を見る。
11. `devcontainer up --workspace-folder $WD_ROOT/workspaces/<呼び名> --config $WD_ROOT/workspaces/<呼び名>/.devcontainer/devcontainer.json --mount-workspace-git-root false`。環境変数`COMPOSE_PROJECT_NAME`を`wd-<呼び名>`にして打ち、devcontainer CLIはcompose projectの名前を、この環境変数、workspaceのディレクトリの`.env`、composeの`name`の順に取るので、コンテナが書ける`.env`や利用者の環境変数で別のprojectを指させないためである。CLIは、docker、compose、`initializeCommand`を、コンテナが書けるworkspaceのディレクトリをcwdにして動かすので、`PATH`から空の要素と相対パスの要素を除いて渡す。wd自身がCLIを起動するときのcwdは、ホストが所有する`$WD_ROOT/workspaces/<呼び名>/.devcontainer/`にする。wdがcompose projectを扱うために打つdevcontainer CLIとdockerは、すべて同じにする。コンテナが無ければ作り、停止中なら起動し、稼働中なら何もしない。失敗したらエラーにする。
12. `wd internal up`。`devcontainer exec`で同じ`--workspace-folder`と`--config`を付け、`/usr/local/wd/wd internal up <name> <SHA> <controlのリポ名> <controlのURL>`を呼ぶ。`<name>`はworkspace.yamlの`name`、`<SHA>`は手順3で取った`origin/HEAD`のSHA、`<controlのリポ名>`はworkspace.yamlの`control:`の値、`<controlのURL>`はその値が指すrepos[]の`url`である。行うこととエラーはコンテナの中のwdの節の`internal up`を見る。`internal up`がエラーになればホストも1で終わる。

repos[]の変更は、増減とも、生成composeを変えるので手順10でエラーになり、手順12は行わない。再作成の後の`up`で取得と除去を行う。

### 手順10の読み取り

`wd internal check`の結果はデータとして受け取り、コンテナと生成物の不一致をどう表示するかの判断にだけ使う。複数の行があるときは上の行が勝つ。dirtyか未pushがあれば発行ソケットが無効になったことは表示しない。

| `internal check`の結果 | 表示する文 |
| --- | --- |
| dirtyまたは未pushがある | 「退避されていない作業がある」。`down`の案内を出さない |
| どちらも無い | 「再作成が要る。`down`してから`up`」 |
| 発行ソケットに接続できない | 「発行ソケットが無効になっている。`down`してから`up`」 |
| 終了1か、書式に合わない行を返した | dirty・未pushは不明として「先にコンテナ内で退避を確かめてから`down --force`」 |

`listen`の行はエラーにするかの判断に使わず、引用ブロックで表示するだけである。dirtyと未pushの判定はコンテナの中のwdの節を見る。

### 名義の選び直し

- 名義は記録に1つ持つ。`--identity`が記録と違えば、引数が勝つ。
- 手順1の前提検査と手順2のfetchは新しい名義で行う。手順9で記録のラベルを書き換える。コンテナの`wd.identity`のラベルが新しい名義と違えば、手順10で「再作成が要る。`down`してから`up`」というエラーにする。コンテナが無ければ手順11で新しい名義のコンテナが立つ。
- 記録の名義台帳のキーがそのホストの名義台帳に無ければ、前提検査でエラーになる。対処は、`--identity`で名義台帳にあるキーを選ぶか、名義台帳にエントリを足すこと。
- `--check`では記録を書き換えず、記録が変わることを表示する。

### `up`がエラーになったときに消すもの

| エラーになった場所 | 入口 | 消すもの |
| --- | --- | --- |
| 手順9より前 | 最初の実体化 | この`up`が作ったcontrolのコピーを消す。workspaceのディレクトリはまだ無い |
| 手順9より前 | 実体化済み | 何も消さない。作り直したcontrolのコピーも残す |
| 手順9以後 | どちらも | 何も消さない。生成物とcontrolのコピーは残り、以後は実体化済みとして扱う |

- 手順11が失敗したら生成物を残してエラーにする。手順12が失敗したら、コンテナを動かしたままエラーにする。どちらも`up`を打ち直せばやり直せる。
- プロセスが途中で強制終了されて残ったcontrolのコピーは、次に同じURLで`up`したときに消して作り直す。使われていないcontrolのコピーを消すコマンドは持たない。手で消す手順はrunbookに書く。

## up --check

`wd up <URL | 呼び名> --check`は、`up`から生成物の書き込みとコンテナの操作を除いたものである。

| 手順 | `--check`での扱い |
| --- | --- |
| 1から8 | `up`と同じに行う。controlのコピーの作成とfetch、workspace.yamlの読み、`.devcontainer/`の読み出しと検査、validate、前提検査、同名projectのラベル照合を含む。名義の変更があれば記録を書き換えず、記録が変わることを表示する |
| 9 | 生成物を計算し、今あるものと比べ、違いの有無を表示する。`.devcontainer/`に書かない。直下の想定外のエントリは表示する |
| 10 | `up`と同じに行う。手順9で計算した生成物とコンテナの不一致の判定、稼働中なら`wd internal check`の読み取りを含む |
| 11と12 | 行わない |

- 終了コードは、`up`ならエラーになる状態で1、手順11に進める状態で0。
- 未実体化のURLでは、手順9より前でエラーになる`up`と同じ規則で、自分が作ったcontrolのコピーを消して終わる。
- 名義の変更があれば、記録を書き換えずに、記録が変わることを表示する。
- 副作用は、controlのコピーの作成とfetchによる`$WD_ROOT/controls/`への書き込みだけである。ネットワークと資格情報を使う。

## 前提検査

`up`と`up --check`が手順1で行う。controlのコピーを作る前、fetchする前に、次の項目を上から順に確かめ、全件を集めてから、欠けたものを示してエラーにする。1つ欠けても残りを確かめる。ただし名義台帳のキーが無いときは試し発行を行わず、キーが無いことだけを表示する。

| 順 | 項目 | 確かめること |
| --- | --- | --- |
| 1 | devcontainer CLI | `devcontainer`が実行できること |
| 2 | docker | `docker`が実行できること |
| 3 | git | `git --version`が示すバージョンが2.32以上であること |
| 4 | 名義台帳のキー | `~/.config/wd/identities.yaml`に、手順1で決めた名義のキーのエントリがあること |
| 5 | 発行ソケットへの試し発行 | `$XDG_RUNTIME_DIR/wd/token.sock`に、その名義で、controlのURLの`<repo>`だけを限定集合とした発行を1回試し、トークンが返ること。名義の型を問わず行う |
| 6 | Linger | 発行サービスを動かす利用者のsystemdでLingerが有効なこと。`loginctl show-user`の`Linger`で確かめる。名義の型を問わず行う |
| 7 | 未公開のバージョン | wdのReleaseに、ホストのwdのバージョンのタグ`v<バージョン>`があり、`install.sh`を持つこと。wdの実行ファイルが持つ表のwdのfeatureと、`agent:`の対応表にある全エージェントのfeatureの参照が、レジストリにあること。workspace.yamlを読む前なので`agent:`の値に依らず対応表の全部を確かめる。無ければタグか参照を示してエラーにする。確かめ方はバージョンの対応と未公開の検出の節を見る |
| 8 | 同名compose projectの照合 | 手順6で呼び名が決まった直後、生成物を書く前に手順7で行う。呼び名がworkspace.yamlの`name`から決まる入口では、controlのコピーを作る前に呼び名が無いためである |

- 試し発行が確かめるものは、発行ソケットの存在、発行サービスの生存、発行サービスがその名義を扱えること、である。github-app型ではさらに、controlのリポがGitHub Appの対象にあることと、PEMの権限と、JWTを拒まれない程度にホストの時計が合っていることが、この1回で分かる。
- SSH agentの検査は無い。
- 前提検査の外に残る診断、コンテナと生成物の不一致、dirtyと未push、発行ソケットが無効になること、は手順10と手順12が表示する。

## down

`wd down <呼び名> [--force]`。コンテナと、`up`が作ったネットワークを消す。消す前に`internal check`を必ず読み、dirtyと未pushの一覧を表示する。生成物とcontrolのコピーとworkspaceのディレクトリは残す。workspaceをホストから消すのは`down`の後に人が行う。workspaceをホストから消すの節を見る。順に行う。

1. 記録を読む。`$WD_ROOT/workspaces/<呼び名>/`が無ければ「実体化されていない。先に`wd up <URL> --identity <キー>`」というエラーにする。記録が無いか検査を通らなければ「記録なし」と表示して進む。`down`は記録が無くても、コンテナとネットワークを自分のrootの照合だけで見つけて消す。壊れたworkspaceを片づける経路がこれだけになるためである。workspace.yamlは読まず、controlのコピーにも触れない。
2. 対象のコンテナを決める。compose project `wd-<呼び名>`のコンテナ、停止中を含む、のうちラベルが一致するものだけを対象にする。ラベルの照合は生成物の記録項目の節の自分のrootの照合を見る。一致しないものは「別の場所のworkspace」として止めも消しもせず、表示する。対象が無ければ「コンテナなし」と表示して手順5に進み、0で終わる。
3. dirtyと未pushの表示と、不一致の検査。対象のコンテナが稼働中なら、`wd internal check`を引数なしで読むだけ実行し、`dirty`と`unpushed`と`listen`の行を引用ブロックで表示する。終了1か、書式に合わない行を返したなら「dirtyと未pushは不明」と表示する。次に、対象のコンテナのハッシュのラベルと、今の生成物のハッシュのラベルを比べる。記録が無ければ比べず、表示するだけで進む。違いがあり稼働中なら、`up`の手順10と同じく外す予定のリポ名を導き、`internal check`の結果のうちそのリポの行だけで判定する。旧集合はコンテナのラベル、新集合は今の生成物のラベルから取る。dirtyか未pushがあれば「退避されていない作業がある」というエラーにする。終了1か、書式に合わない行を返していたなら不明として「先にコンテナ内で退避を確かめてから`down --force`」というエラーにする。発行ソケットが無効になったという報告では`down`をエラーにしない。停止中のコンテナでは検査できないので、表示せずに進む。`--force`では検査の結果でエラーにしないが、`internal check`を読んで表示することは飛ばさない。
4. 対象のコンテナをIDで指定して止め、消す。`docker compose down`相当をコンテナIDで行い、project名だけで`compose down`しない。生成composeはnamed volumeを宣言しないので、`down`が残すvolumeは無い。コンテナに付いていたvolumeはコンテナと一緒に消す。
5. ネットワーク`wd-<呼び名>_default`を消す。ラベル`wd.workdir`が`$WD_ROOT/workspaces/<呼び名>/.devcontainer`と一致し、記録があればラベル`wd.control`と`wd.name`も記録と一致し、接続中のコンテナが無いときだけ、IDで指定して消す。`wd.workdir`が一致しなければ、手順2のコンテナと同じく「別の場所のworkspaceのネットワーク」と表示し、消さずに進む。`wd.workdir`が一致し、`wd.control`か`wd.name`が記録と一致しなければ「記録と一致しないネットワーク」と表示してエラーにする。接続中のコンテナがあればその名前を表示してエラーにする。ネットワークが無ければ何もしない。`--force`でも同じである。ラベルは生成物の記録項目の節のネットワークのラベルを見る。

コンテナの作り直しは`down`してから`up`で行う。1つの操作にまとめない。

## 生成物

生成物は、`.devcontainer/compose.yaml`と`.devcontainer/devcontainer.json`の2つと、controlの`.devcontainer/`から写したファイルである。置き場は`$WD_ROOT/workspaces/<呼び名>/.devcontainer/`で、ホストが所有する。コンテナには`/workspaces/<name>/.devcontainer`に読み取り専用で重ねるので、コンテナの中からは書けない。書くのは`up`だけで、人はホストでもコンテナの中でも書かない。人が書くのはcontrolの`.devcontainer/`で、controlへのPRで承認を受ける。同じディレクトリの`devcontainer-lock.json`は生成物ではなく、比較にも入力にも使わない。wdは、自分のrootのコンテナが無いときだけ、これをcontrolの`.devcontainer/devcontainer-lock.json`と同じ内容にし、controlに無ければ消す。その後はdevcontainer CLIが書き足す。controlの`.devcontainer/devcontainer-lock.json`は、写すものの表のとおり、ハッシュの対象に入る。

生成の入力は次の3つだけである。

| 入力 | 使う値 |
| --- | --- |
| workspace.yaml | `name`、`agent`、repos[]の`name`と`url` |
| controlの`.devcontainer/` | devcontainer.jsonの内容と、写すファイルのパスとmodeと内容。workspace.yamlと同じSHAのtreeから読む |
| ホストで解決する値 | 呼び名、controlの識別子、名義台帳のキーとそのエントリの`login`と`email`、ホストのwdのバージョン、wdの実行ファイルが持つfeatureのバージョンの表、発行ソケットの絶対パス、`.devcontainer/`の絶対パス |

今ある生成物、マウントされたworkspaceのディレクトリの中身、コンテナの中のファイルは入力にしない。今ある生成物から読むのは記録のラベルだけで、生成物の記録項目の節を見る。

生成器は、wdが書く項目を固定のテンプレートの決まった位置にだけ置く。controlの値は、下の規則で決めた位置にだけ置く。compose.yamlでは、入力の値を含む行は、値を二重引用符で囲んで書く。二重引用符の中では、二重引用符と`\`を`\`で退避し、`$`は`$$`にする。composeの補間を受けないためである。compose.yamlに書くcontrolの値、つまり`image`と`build`の中の文字列が、0x00から0x1F、0x7F、U+0080からU+009F、U+2028、U+2029、U+FFFE、U+FFFFを含めば、手順4でエラーになる。同じバージョンのwdは同じ入力から同じバイト列を作る。compose.yamlとdevcontainer.jsonは`0644`で書く。`up`は生成物のすべてのファイルを計算し、`.devcontainer/`にあるものと内容とmodeをバイト単位で比べ、違うファイルだけを書く。無ければ作る。計算した生成物に無いファイルと、空になったディレクトリは消す。`devcontainer-lock.json`は比べず、手順9の規則で、自分のrootのコンテナが無いときだけ書くか消す。読む前と書く前の検査はホストが読むパスの一覧と検証の節を見る。

生成物は自己完結である。ホストで解決した値は文字列として書き込み、wdが書く項目に`${...}`の書式の環境変数の参照を持たない。controlのdevcontainer.jsonは、ホストの環境を参照する`${localEnv:…}`と`${env:…}`と、ホストのパスを参照する`${localWorkspaceFolder}`と`${localWorkspaceFolderBasename}`を、`:`で始まる既定値の付いた書き方も含めて持てず、持てばエラーにする。コンテナの中で解決される参照は通す。wdを介さず、`devcontainer up`に`--workspace-folder`でworkspaceのディレクトリ、`--config`でこのdevcontainer.jsonを指して打っても、`up`が立てるのと同じコンテナが立つ。ホストのパスが生成物に出るのは、発行ソケットの絶対パスと、ネットワークのラベル`wd.workdir`の2箇所だけである。workspaceのディレクトリはcompose.yamlからの相対パス`..`で指す。

### controlの`.devcontainer/`から写すもの

controlの`.devcontainer/`の下のファイルを、controlでのパスのまま`$WD_ROOT/workspaces/<呼び名>/.devcontainer/`に写す。Dockerfile、buildのcontext、ローカルのfeatureへの相対パスが、そのまま効く。読み方はcontrolのコピーの節の`.devcontainer/`の読み出しを見る。

| 規則 | 内容 |
| --- | --- |
| 写すもの | `.devcontainer/`の下の通常ファイル。modeは`100644`か`100755`。書くときのmodeは`0644`か`0755`で、umaskに依らない。内容は変えない |
| 写す時期が違うもの | `.devcontainer/devcontainer-lock.json`は、自分のrootのコンテナが無いときだけ写す。コンテナを作るときに、controlのfeatureの版をcontrolのlockで固定するためである。wdが足す2つのfeatureの行は、devcontainer CLIが`up`のときに足す。`--frozen-lockfile`は使わない。controlのlockにwdが足すfeatureの行が無く、一致しないためである |
| 写さないもの | `.devcontainer/devcontainer.json`は、下の規則で書き直して書く |
| エラーにするもの | modeが`120000`のsymlink、`160000`のsubmodule、`100644`と`100755`以外のmode。パス名の規則に合わないもの。上限を超えるもの。`.devcontainer/`の直下の最初の成分が`compose.yaml`か`devcontainer-lock.json`のパスで、`.devcontainer/devcontainer-lock.json`というファイルそのものは除く。wdが書くファイルと、devcontainer CLIが書くファイルと重なるためである |
| パス名 | `/`で区切った各成分が、空でなく、`.`でも`..`でもなく、大文字と小文字を区別せずに`.git`でなく、UTF-8で、0x00から0x1Fと0x7Fを含まない |
| 上限 | `.devcontainer/`の下のファイルは1024個以下で、内容の合計は16 MiB以下。数と合計には、書き直して書くdevcontainer.jsonと、`.devcontainer/devcontainer-lock.json`を入れる。devcontainer.jsonは1 MiB以下 |

### controlのdevcontainer.jsonの検査

`up`の手順4で行う。通らなければ何も書かずにエラーにする。`wd validate`の対象ではなく、controlのCIは行わない。

読み方はJSONCである。UTF-8で、先頭のBOMは無視する。`//`と`/* */`のコメントと、`}`と`]`の前のカンマを許す。最上位は1つのオブジェクトで、入れ子は最上位を1段目と数えて16段までである。同じオブジェクトに同じキーが2回あればエラーにする。読めなければ行番号と列番号と理由を示す。手順4のエラーには、devcontainer.jsonの中の行番号と列番号を付ける。無いキーには、最上位のオブジェクトの位置を付ける。

| キー | 検査 | 生成物での扱い |
| --- | --- | --- |
| `image` | 文字列。`build`と同時に持たない | compose.yamlの`services.dev.image`に書く。devcontainer.jsonには書かない |
| `build` | オブジェクト。キーは`dockerfile`、`context`、`args`、`target`だけ。`dockerfile`は必須で文字列。`context`と`target`は文字列。`args`は、キーが`^[A-Za-z_][A-Za-z0-9_]*$`に合い、値が文字列のオブジェクト | compose.yamlの`services.dev.build`に書く。devcontainer.jsonには書かない |
| `image`と`build` | どちらか1つだけがある |  |
| `image`と`build`の中の文字列 | 0x00から0x1F、0x7F、U+0080からU+009F、U+2028、U+2029、U+FFFE、U+FFFFを含まない。compose.yamlに書くので、二重引用符の中に書けない文字を持ち込まないためである |  |
| `dockerfile`のパス | `.devcontainer/`からの相対パスとして読み、`.`と`..`を字句の上で正規化する。`/`で始まるもの、正規化した結果が`..`で始まるもの、つまり`.devcontainer/`の外を指すものはエラーにする | `build`の表のとおり |
| `build`の`context` | 無いか`.`のときだけ受け付ける。ほかの値はエラーにする。buildの文脈は常に`.devcontainer/`である | `build`の表のとおり |
| 最上位の`dockerFile`と`context` | あればエラーにし、キーを示す。`build`に書く |  |
| `dockerComposeFile` | あればエラーにする。compose形式の構成は受け付けない |  |
| `service`、`runServices`、`workspaceFolder`、`workspaceMount` | あればエラーにし、キーを示す。wdが決める |  |
| `features` | オブジェクト。各参照から、`@<ダイジェスト>`と、最後の`/`より後の`:<タグ>`を除き、大文字と小文字を区別せずに比べる。wdのfeatureか、`agent:`の対応表のfeatureの、同じように除いたものと同じならエラーにし、その参照を示す。バージョンは問わない | controlの並びのまま書き、後ろにwdが足す2つを足す。featureとバージョンの節を見る |
| `remoteUser` | 文字列 | controlの値をそのまま書く。無ければ書かない |
| `containerEnv`、`remoteEnv` | オブジェクト。名前が`WD_`で始まるもの、compose.yamlの環境変数の表にある名前、`PATH`のどれかならエラーにし、名前を示す。`PATH`はwdのfeatureが決め、足すときはDockerfileの`ENV`で書く | 値を変えずに書く |
| すべての文字列 | キーにも値にも、`${localEnv:`で始まる参照、`${env:`で始まる参照、`${localWorkspaceFolder}`、`${localWorkspaceFolderBasename}`を含まない。`:`で始まる既定値の付いた書き方も含む。コメントは対象外 |  |
| 上に無いキー | 検査しない | 値を変えずに書く |

上に無いキーには、`initializeCommand`とライフサイクルのコマンド、`mounts`、`runArgs`、`privileged`、`capAdd`、`securityOpt`、`forwardPorts`、`appPort`、`customizations`、featureのoption、`build`の中のDockerfileが含まれる。controlのfeatureのメタデータが宣言する`mounts`、`privileged`、`capAdd`、`entrypoint`も同じである。wdはこれらを検査せず、許す範囲を決めない。範囲は未決。shokkunrf/autopilot-sandbox#128で決める。

### compose.yamlの項目

表に無い項目は書かない。`image`と`build`のどちらを書くかは、controlのdevcontainer.jsonが決める。

| 項目 | 値 | 種別 |
| --- | --- | --- |
| `name` | `wd-<呼び名>` | ホストで解決する値 |
| `services` | `dev`の1つだけ | 固定 |
| `services.dev.image` | controlのdevcontainer.jsonの`image`。`build`があれば書かない | controlの値 |
| `services.dev.build` | controlの`build`から導く。下の表。`image`があれば書かない | controlの値 |
| `services.dev.init` | `true` | 固定 |
| `services.dev.command` | `sleep infinity` | 固定 |
| `services.dev.volumes`の1行目 | `..:/workspaces/<name>` | workspace.yamlの値 |
| `services.dev.volumes`の2行目 | `../.devcontainer:/workspaces/<name>/.devcontainer:ro` | workspace.yamlの値 |
| `services.dev.volumes`の3行目 | `<発行ソケットの絶対パス>:/wd/token.sock` | ホストで解決する値 |
| `services.dev.environment` | 下の環境変数の表の全項目 |  |
| `services.dev.labels` | 生成物の記録項目の節の5つ |  |
| `networks` | 最上位に`default`を1つ宣言し、`labels`に生成物の記録項目の節のネットワークのラベルの3つを付ける |  |

`services.dev.build`の中は次のとおりで、この順に書く。値は二重引用符で囲む。

| 項目 | 値 |
| --- | --- |
| `context` | `.`。controlの`build.context`は無いか`.`だけなので、常にcompose.yamlのあるディレクトリ、つまり`.devcontainer/`を指す |
| `dockerfile` | controlの`build.dockerfile`を、検査の表のとおり正規化した`.devcontainer/`からの相対パス |
| `args` | controlの`build.args`。キーも二重引用符で囲み、controlの並びのまま書く。無ければ書かない |
| `target` | controlの`build.target`。無ければ書かない |

発行ソケットのホスト側のパスは`$XDG_RUNTIME_DIR/wd/token.sock`である。`XDG_RUNTIME_DIR`が無ければ`/run/user/<uid>`を使う。生成時に絶対パスに解決して書き、ソケットのファイル1つをbindする。ディレクトリではbindしない。名義の型がappでもuserでも同じ行を書く。SSH agentのソケットはbindしない。

環境変数は次のとおりで、名義の型による分岐は無い。controlの`containerEnv`と`remoteEnv`はここに書かず、devcontainer.jsonに通す。

| 環境変数 | 値 |
| --- | --- |
| `WD_WORKSPACE` | workspace.yamlの`name` |
| `WD_IDENTITY` | 記録する名義台帳のキー |
| `WD_TOKEN_REPOS` | repos[]の各`url`の`<repo>`から末尾の`.git`を除いたものを、repos[]の順に空白1つで連結したもの |
| `CLAUDE_CONFIG_DIR` | `/workspaces/<name>/.wd/claude`。`<name>`はworkspace.yamlの`name` |
| `GIT_AUTHOR_NAME`と`GIT_COMMITTER_NAME` | 名義台帳のそのキーのエントリの`login` |
| `GIT_AUTHOR_EMAIL`と`GIT_COMMITTER_EMAIL` | 名義台帳のそのキーのエントリの`email` |
| `GIT_CONFIG_COUNT` | `2` |
| `GIT_CONFIG_KEY_0` | `credential.helper` |
| `GIT_CONFIG_VALUE_0` | `/usr/local/wd/wd internal credential` |
| `GIT_CONFIG_KEY_1` | `url.https://github.com/.insteadOf` |
| `GIT_CONFIG_VALUE_1` | `git@github.com:` |

`CLAUDE_CONFIG_DIR`はClaude Codeの認証と利用者単位の設定と会話の記録の置き場を指す。workspaceのディレクトリのbindで届くので、bindを足さない。ホストの`~/.claude`と`~/.claude.json`はbindしない。

`insteadOf`とcredential helperの対象hostは`github.com`である。repos[]の`url`のhostはvalidateが`github.com`だけに限るので、他のhostのURLは生成物に出ない。`GIT_CONFIG_*`はコンテナの全プロセスに届くので、`internal up`がセッションの外で行うfetchにも効く。`safe.directory`は書かない。`GH_TOKEN`と`SSH_AUTH_SOCK`は書かない。

### devcontainer.jsonの項目

controlのキーを除き、表に無いキーは書かない。

| キー | 値 | 種別 |
| --- | --- | --- |
| `dockerComposeFile` | `["compose.yaml"]` | 固定 |
| `service` | `"dev"` | 固定 |
| `workspaceFolder` | `"/workspaces/<name>"` | workspace.yamlの値 |
| `remoteUser` | controlの値。controlに無ければ書かない | controlの値 |
| `features` | controlのfeature、wdのfeature、エージェントの順。wdのfeatureとエージェントはfeatureとバージョンの節の2つ | controlの値と、wdの実行ファイルが持つfeatureのバージョンの表と、ホストのwdのバージョンとworkspace.yamlの`agent` |
| 上以外のキー | controlのdevcontainer.jsonのキーを、`image`と`build`を除いて、値を変えずに書く | controlの値 |

書く順と書式は固定である。

- 最上位のキーは、`dockerComposeFile`、`service`、`workspaceFolder`の順に先頭へ置く。続けてcontrolのキーを、`image`と`build`を除いて、controlの並びのまま置く。`features`はcontrolでの位置に置く。controlに`features`が無ければ最後に置く。
- 入れ子のオブジェクトのキーの並びは、controlのままである。`features`の中は、controlのfeature、wdのfeature、エージェントの順である。
- インデントは半角空白2つ、改行はLFで、最後の行もLFで終える。オブジェクトのメンバーと配列の要素は1行に1つ書く。空のオブジェクトと配列は`{}`と`[]`と書く。コメントは書かない。
- 文字列は読んだ値から書き直す。二重引用符と`\`は`\`で退避し、0x08、0x09、0x0A、0x0C、0x0Dは`\b`、`\t`、`\n`、`\f`、`\r`、それ以外の0x00から0x1Fは、小文字の16進4桁を使った`\u00xx`で書く。他の文字はUTF-8のまま書く。数と`true`、`false`、`null`は、読んだ表記のまま書く。

### 書かないもの

wd自身が書かないものの表である。controlのdevcontainer.jsonから通すキーには当てはまらない。controlが書けばそのまま生成物に入り、wdは検査しない。許す範囲は未決。shokkunrf/autopilot-sandbox#128で決める。

| ファイル | wd自身が書かないもの |
| --- | --- |
| compose.yaml | `ports`、`restart`、最上位の`volumes`、`env_file`、`dev`以外のservice。`build`は、controlのdevcontainer.jsonに`build`があるときだけ書く |
| devcontainer.json | `forwardPorts`、`appPort`、`initializeCommand`、`onCreateCommand`、`updateContentCommand`、`postCreateCommand`、`postStartCommand`、`postAttachCommand`、`waitFor`、`mounts`、`runServices`、`overrideCommand`、`containerEnv`、`remoteEnv`、`customizations` |

コンテナの中のgitはすべてhttpsとcredential helperで動き、sshを使わないので、wdはknown_hostsを書かない。wdはホストで実行されるキーを書かず、ポートをホストに公開しない。コンテナごとにネットワークが分かれるので、wdが書く構成では、コンテナの中のポートは他のworkspaceと競合しない。VS Codeの自動ポート転送は生成物の外である。wdはnamed volumeを宣言しない。コンテナを作り直すと、bindしたディレクトリの外にある状態は消える。

### 例

値は例である。呼び名と`name`が`autopilot`、名義台帳のキーが`bot`、wdのバージョンが`2.0.0`、wdの実行ファイルが持つ表のwdのfeatureのバージョンが`2.0.0`、`$WD_ROOT`が`/home/me/wd`のとき。controlの`.devcontainer/`が次の2つのファイルを持つ。`Dockerfile`は`image`の代わりに`build`で指し、wdが使うツールとremoteUserの利用者をimageに入れる。

```jsonc
// controlの.devcontainer/devcontainer.json
{
  // ツールはDockerfileで入れる
  "name": "autopilot",
  "build": {
    "dockerfile": "Dockerfile",
    "args": { "UBUNTU_VERSION": "24.04" },
  },
  "remoteUser": "dev",
  "containerEnv": { "TZ": "Asia/Tokyo" },
  "features": {
    "ghcr.io/devcontainers/features/node:1": { "version": "22" },
  },
}
```

```dockerfile
# controlの.devcontainer/Dockerfile。生成物にそのまま写す
ARG UBUNTU_VERSION
FROM ubuntu:${UBUNTU_VERSION}
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl git gh tmux \
    && userdel --remove ubuntu && useradd --create-home dev
```

生成物のcompose.yaml。

```yaml
name: "wd-autopilot"
services:
  dev:
    build:
      context: "."
      dockerfile: "Dockerfile"
      args:
        "UBUNTU_VERSION": "24.04"
    init: true
    command: sleep infinity
    volumes:
      - "..:/workspaces/autopilot"
      - "../.devcontainer:/workspaces/autopilot/.devcontainer:ro"
      - "/run/user/1000/wd/token.sock:/wd/token.sock"
    environment:
      WD_WORKSPACE: "autopilot"
      WD_IDENTITY: "bot"
      WD_TOKEN_REPOS: "autopilot-sandbox wd"
      CLAUDE_CONFIG_DIR: "/workspaces/autopilot/.wd/claude"
      GIT_AUTHOR_NAME: "example-bot[bot]"
      GIT_AUTHOR_EMAIL: "12345+example-bot[bot]@users.noreply.github.com"
      GIT_COMMITTER_NAME: "example-bot[bot]"
      GIT_COMMITTER_EMAIL: "12345+example-bot[bot]@users.noreply.github.com"
      GIT_CONFIG_COUNT: "2"
      GIT_CONFIG_KEY_0: "credential.helper"
      GIT_CONFIG_VALUE_0: "/usr/local/wd/wd internal credential"
      GIT_CONFIG_KEY_1: "url.https://github.com/.insteadOf"
      GIT_CONFIG_VALUE_1: "git@github.com:"
    labels:
      wd.control: "github.com/shokkunrf/autopilot-sandbox"
      wd.name: "autopilot"
      wd.identity: "bot"
      wd.repos: "sandbox,wd"
      wd.hash: "<sha256の16進64桁>"
networks:
  default:
    labels:
      wd.control: "github.com/shokkunrf/autopilot-sandbox"
      wd.name: "autopilot"
      wd.workdir: "/home/me/wd/workspaces/autopilot/.devcontainer"
```

生成物のdevcontainer.json。controlの`build`は消え、wdの3つのキーが先頭に付き、`features`の末尾にwdのfeatureとエージェントが付く。`remoteUser`と`containerEnv`はcontrolの値のままである。

<!-- prettier-ignore -->
```json
{
  "dockerComposeFile": [
    "compose.yaml"
  ],
  "service": "dev",
  "workspaceFolder": "/workspaces/autopilot",
  "name": "autopilot",
  "remoteUser": "dev",
  "containerEnv": {
    "TZ": "Asia/Tokyo"
  },
  "features": {
    "ghcr.io/devcontainers/features/node:1": {
      "version": "22"
    },
    "ghcr.io/shokkunrf/devcontainer-features/wd:2.0.0": {
      "version": "v2.0.0"
    },
    "ghcr.io/shokkunrf/devcontainer-features/claude-code:1.1.3": {}
  }
}
```

`.devcontainer/`には、この2つのほかに、写した`Dockerfile`が置かれる。

## 生成物の記録項目

記録はcompose.yamlの`services.dev.labels`に置く5つのラベルである。コンテナにも同じラベルが付くので、存在するコンテナが作成時に持った値を`docker inspect`で読める。横断の索引は持たない。記録はworkspaceごとで、workspaceを消せば一緒に消える。

| ラベル | 値 | 書式 | 出どころ |
| --- | --- | --- | --- |
| `wd.control` | controlの識別子`<host>/<owner>/<repo>` | controlのコピーの節の置き場と識別子の書式。3成分とも小文字 | 最初の実体化で与えたURL。以後は記録 |
| `wd.name` | workspace.yamlの`name` | 呼び名の節の名前の書式 | 生成時のworkspace.yaml |
| `wd.identity` | 名義台帳のキー | 名前の書式 | `--identity`の値。以後は記録 |
| `wd.repos` | repos[]の`name`をrepos[]の順に`,`で連結したもの | 各要素が名前の書式に合う。空と重複は不可 | 生成時のworkspace.yaml |
| `wd.hash` | 生成物のハッシュ | `^[0-9a-f]{64}$` | 生成器 |

5つのうちホストで行った選択をコピーしたものは`wd.control`と`wd.identity`の2つである。`wd.name`と`wd.repos`と`wd.hash`は生成時のworkspace.yamlと生成物のコピーで、一致の検査に使う。

### ハッシュ

`wd.hash`の対象は、生成したcompose.yamlから`wd.hash`の行1行を改行ごと除いた全文と、生成したdevcontainer.jsonの全文と、写したファイルの並びを、この順に連結したバイト列である。値はそのSHA-256の16進小文字64桁。写したファイルの並びには、controlの`.devcontainer/devcontainer-lock.json`を、写す時期によらず入れる。生成物の置き場にある今の`devcontainer-lock.json`は対象に入れない。生成器はハッシュを計算してから`wd.hash`の行を差し込む。読む側は`wd.hash`の行を除いて同じ計算をする。

写したファイルの並びは、写したファイルを、`.devcontainer/`からの相対パスのUTF-8のバイト列の昇順に並べ、1ファイルごとに次のバイト列を連結したものである。

| 順 | 中身 |
| --- | --- |
| 1 | mode。ASCIIの`100644`か`100755` |
| 2 | 空白1つ |
| 3 | 内容のバイト数。ASCIIの10進数 |
| 4 | 空白1つ |
| 5 | `.devcontainer/`からの相対パス。UTF-8 |
| 6 | LF1つ |
| 7 | 内容のバイト列 |

パス名は改行を含まないので、1ファイルの区切りは曖昧にならない。写したファイルが無ければ、並びは空である。controlのDockerfileなどが変わるとハッシュが変わるので、`up`は既存のコンテナとの不一致として「再作成が要る。`down`してから`up`」というエラーにする。

### 誰がいつ読むか

| 読む側 | 読む場所 | 読む項目 | 用途 |
| --- | --- | --- | --- |
| 呼び名で指したコマンド | `$WD_ROOT/workspaces/<呼び名>/.devcontainer/compose.yaml` | `wd.control`、`wd.name`、`wd.identity` | controlの識別子、`name`の一致、名義 |
| `up <URL>` | `$WD_ROOT/workspaces/`直下の全ディレクトリのcompose.yaml | `wd.control` | 実体化済みの判定 |
| `up`、`down`、`open`、`close`、`ls` | project `wd-<呼び名>`のコンテナのラベル | `com.docker.compose.project.working_dir` | 自分のrootの照合 |
| `up`、`down` | 自分のrootのコンテナのラベル | `wd.hash`、`wd.repos` | 生成物との不一致の判定と、外す予定のリポの旧集合 |
| `ls` | 自分のrootのコンテナのラベル | `wd.identity` | 記録の名義と違えば再作成待ちと表示 |
| `down` | ネットワーク`wd-<呼び名>_default`のラベル | `wd.control`、`wd.name`、`wd.workdir` | 消す前の一致の検査 |

ファイルから読むときは`services.dev.labels`の5行だけを読む。1行の書式は`      wd.<キー>: "<値>"`である。他の行は入力にしない。

### 読むたびの検査

記録を読むたびに、上の表の書式で全項目を検査する。5つのラベルが1つずつ揃っていないか、どれかが書式に合わなければ、その記録は使わない。

| 読んだ場所 | 通らないときのエラー | 対処 |
| --- | --- | --- |
| compose.yaml | 「記録なし」 | `wd down <呼び名>`してからディレクトリを手で消し、`wd up <URL>`で作り直す |
| コンテナのラベル | 「コンテナの記録が壊れている」とコンテナIDとラベル名を表示する | `wd down <呼び名> --force` |

### 自分のrootの照合

compose project `wd-<呼び名>`のコンテナは、停止中を含めて列挙する。各コンテナのラベル`com.docker.compose.project.working_dir`が`$WD_ROOT/workspaces/<呼び名>/.devcontainer`と文字列として一致するものだけを、自分のworkspaceのコンテナとして扱う。一致しないコンテナは「別の場所のworkspace」として止めも消しもしない。`ls`はそれを「別の場所」と表示する。`up`の手順7は、一致しないコンテナが1つでもあれば「別の場所のworkspaceが同名で存在する」というエラーにする。`down`はコンテナをIDで指定して消し、project名だけで`docker compose down`を打たない。`com.docker.compose.project.working_dir`の値がどうなるかは未実測である。devcontainer CLIが複数の`-f`で呼ぶcomposeでも、このラベルの値が`$WD_ROOT/workspaces/<呼び名>/.devcontainer`になるか、symlinkを解決するかを実測し、文字列のままの`$WD_ROOT`とrealpathのどちらが入るかで比べる文字列をどちらにするかを決める。

### ネットワークのラベル

生成composeは最上位の`networks:`に`default`を宣言し、`labels`に`wd.control`と`wd.name`と`wd.workdir`の3つを付ける。`wd.control`と`wd.name`の値はコンテナの記録と同じで、`wd.workdir`の値は`$WD_ROOT/workspaces/<呼び名>/.devcontainer`の絶対パスである。`up`が作ったネットワークは`down`が消す。`down`は、コンテナを消した後、名前が`wd-<呼び名>_default`で、この3つのラベルが記録と自分のrootに一致し、接続中のコンテナが無いネットワークだけを消す。`wd.workdir`が一致しなければ「別の場所のworkspaceのネットワーク」と表示して消さずに進み、`wd.workdir`が一致して`wd.control`か`wd.name`が一致しなければエラーにし、接続中のコンテナがあればその名前を表示してエラーにする。`wd.identity`と`wd.repos`と`wd.hash`はネットワークに付けない。ネットワークのラベルは消す前の一致の検査にだけ使い、名義と生成物の不一致の判定はコンテナの記録で行う。composeが`networks.default.labels`をそのままネットワークのラベルにすることと、devcontainer CLIが呼ぶcomposeでもそれが保たれることは未実測である。

## featureとバージョン

生成器がdevcontainer.jsonの`features`に足すのは次の2つだけで、controlの`features`の後に、この順に書く。利用者のfeatureは、controlのdevcontainer.jsonの`features`に書く。wdはcontrolのfeatureの中身を検査せず、controlでの並びのまま通す。controlがこの2つのfeatureを、バージョンを問わず挙げればエラーにする。検査は生成物の節のcontrolのdevcontainer.jsonの検査を見る。wdの実行ファイルをコンテナに入れる決定はADR-0035を見る。

| feature | 参照 | option | バージョンの出どころ |
| --- | --- | --- | --- |
| wdのfeature | `ghcr.io/shokkunrf/devcontainer-features/wd:<バージョン>` | `"version": "v<wdのバージョン>"` | 参照のバージョンはwdの実行ファイルが持つ表。`version`はホストのwdのバージョン |
| エージェント | `agent:`の値から下の対応表で導く | 無し | wdの実行ファイルが持つ表 |

wdが足す2つともfeatureの参照のバージョンはexactで、majorだけやmajor.minorだけの参照と`latest`は書かない。wdのfeatureの`version`optionは、先頭に`v`を付けたホストのwdのバージョンで、wdのReleaseのタグと同じである。featureのバージョンは、wdの実行ファイルが表として持ち、wdのリリースで上げる。wdのfeatureは別のリポにあるので、そのバージョンはwdのバージョンと別に動く。同じバージョンのwdは、同じcontrolのcommitから、どのホストでも同じ`features`を書く。controlのfeatureのバージョンは、controlが書いたとおりである。

### wdのfeatureの表

| feature | 参照 |
| --- | --- |
| wdのfeature | `ghcr.io/shokkunrf/devcontainer-features/wd:<バージョン>` |

表はwdの実行ファイルが持つ。featureのバージョンを上げるにはwdのリリースが要る。

### `agent:`の対応表

| `agent:`の値 | feature |
| --- | --- |
| `claude` | `ghcr.io/shokkunrf/devcontainer-features/claude-code:<バージョン>` |

表に無い値は`validate`が、その値と許す語を示してエラーにする。表はwdの実行ファイルが持ち、語を足すにはwdのリリースが要る。

### wdのfeatureが行うこと

wdのfeatureは、wdとは別のリポの共用のfeatureである。wdのリポはfeatureをレジストリに公開しない。idは`wd`で、wdの生成物が指すのはメジャー版が2のfeatureである。2.xは、wdのv2を、workspaceのコンテナの中のwdとして入れるだけで、optionは`version`だけである。1.xはwdのv1（shellのwd）を人が使うCLIとして入れるもので、wdの生成物は使わない。行うことは次の2つだけである。

1. optionの`version`が指すReleaseから`https://github.com/shokkunrf/wd/releases/download/<version>/install.sh`を取り、imageのビルドの中でrootとして`--container`を付けて実行する。`<version>`は`v`付きのタグである。v1以前のタグは受け付けない。`latest`は、その時点の最新のReleaseがv2以上のときだけ受け付ける。wdの生成物は`latest`を渡さない。
2. featureのdevcontainer-feature.jsonの`containerEnv`で`PATH`を`/usr/local/wd:${PATH}`にする。`gh`のshimが本来の`gh`より前に来るためである。VS Codeのターミナルと`devcontainer exec`の全セッションで効く。

featureのメタデータは`containerEnv`だけを持つ。`mounts`、`privileged`、`capAdd`、`securityOpt`、`entrypoint`、`init`は宣言しない。featureは`.gitconfig`もknown_hostsも書かない。マウント上のwdリポにあるものは、ホストもコンテナも実行しない。

### `install.sh --container`が行うこと

`install.sh`はReleaseの配布物のインストーラで、自分のバージョンが埋め込んである。ホストとコンテナで同じファイルを使い、引数が無ければホストに`wd`だけを入れ、`--container`ならコンテナに次のものを入れる。ダウンロードとチェックサムの確かめはどちらも同じである。`--container`では、次の順に行い、1つでも失敗すれば`/usr/local/wd/`を変えず、作った一時のものを消して、非0で終わる。

1. rootで、Linuxのx86_64のときだけ進む。そうでなければ失敗する。
2. 同じReleaseから、`wd-linux-x86_64.tar.gz`と`SHA256SUMS`を取る。
3. `SHA256SUMS`にあるtar.gzの行と、取ったtar.gzのチェックサムが一致することを確かめる。一致しなければ失敗する。
4. 一時のディレクトリにtar.gzを展開し、その最上位のディレクトリの中の`wd`と、ライセンスの表示の3つを使う。`/usr/local/`の下に新しいディレクトリを作って、下の表のものを置く。`gh`と`hooks/pre-push`のshimは、`install.sh`が書く。
5. 置き先の`/usr/local/wd`がsymlinkであれば失敗する。そうでなければ新しいディレクトリと入れ替える。入れ替えは、古い`/usr/local/wd/`を別の名前に移し、新しいディレクトリを`/usr/local/wd/`へ移し、古いものを消す順に行う。

置くものは次のとおりである。所有者はrootである。コンテナの中のrootの扱いは未決。shokkunrf/autopilot-sandbox#64で決める。

| パス | mode | 中身 |
| --- | --- | --- |
| `/usr/local/wd/wd` | 0755 | コンテナの中のwdの実行ファイル。コンテナの中で使うのは、`internal`の各verbと`set`と`validate`と、credential helperとして`gh`のshimとpre-push hookが呼ぶサブコマンドである。verbはコンテナの中のwdの節の動詞の一覧を見る |
| `/usr/local/wd/gh` | 0755 | `gh`のshim。`PATH`で本来の`gh`より前に置かれる。`exec /usr/local/wd/wd internal gh "$@"`だけを行い、判定を持たない。引数、標準入出力、環境変数をそのまま渡し、終了コードをそのまま返す |
| `/usr/local/wd/hooks/pre-push` | 0755 | 共有bareの`core.hooksPath`で設定するhook。`exec /usr/local/wd/wd internal pre-push "$@"`だけを行い、判定を持たない。引数、標準入出力、環境変数をそのまま渡し、終了コードをそのまま返す。設定の仕方はコンテナの中のwdの節の`internal up`を見る |
| `/usr/local/wd/licenses/` | 0644 | `LICENSE`、`THIRD-PARTY-NOTICES.txt`、`COPYRIGHT-rust-library.html`の3つ。wdのライセンスと、実行ファイルに含まれる第三者のライセンスの表示 |

credential helperのshimは置かない。credential helperは、生成物が`credential.helper`の値として`/usr/local/wd/wd internal credential`を登録する。gitは、絶対パスで始まるhelperの値を、引数を含めてそのまま実行し、末尾に操作名を足す。

instanceに置くCLAUDE.mdの雛形と、`.claude/skills/`に置くスキルは、wdの実行ファイルが持つ。`internal open`が実行ファイルの中から書き、`/usr/local/wd/`には置かない。

`gh`のshimと`hooks/pre-push`はshで動くので、imageに`/bin/sh`が要る。imageに要るものはimageに要るものの小節を見る。

### `gh`のshimとcredential helper

| 仕組み | 動き |
| --- | --- |
| `/usr/local/wd/gh` | `/wd/token.sock`がソケットとしてあれば、`WD_IDENTITY`と`WD_TOKEN_REPOS`で発行ソケットにトークンを求め、`GH_TOKEN`に載せて本来の`gh`を実行する。無ければ本来の`gh`をそのまま実行する。ソケットがあってトークンを得られなければ、本来の`gh`を実行せずにエラーにする。本来の`gh`は`PATH`の絶対パスの要素から`/usr/local/wd`を除いて探す。終了コードは本来の`gh`のものをそのまま返す |
| `/usr/local/wd/wd internal credential` | gitのcredential helperで、操作名はgitが末尾に足す。`get`で、`protocol=https`かつ`host=github.com`のときだけ、発行ソケットから得たトークンを`username=x-access-token`と`password=<トークン>`で返す。それ以外は何も返さない。`store`と`erase`は無視する |

表は外から見える動きで、判定と実行は`/usr/local/wd/wd`のサブコマンドが行う。

`insteadOf`とcredential helperの対象hostは`github.com`である。repos[]の`url`のhostは`github.com`だけなので、helperが何も返さないURLはrepos[]に無い。トークンは`/dev/shm/wd-token-<uid>`にキャッシュし、残り寿命が5分を切ったら取り直す。ディスクには置かない。名義がgithub-app型でもgithub-user型でも、同じファイルと同じ経路を使う。

### imageに要るもの

wdはimageに何も足さず、Dockerfileに`RUN`も足さない。次のものは、controlのDockerfileかimageが持つ。

| 要るもの | 使う場面 |
| --- | --- |
| `/bin/sh` | `/usr/local/wd/`の`gh`のshimと`hooks/pre-push`、`install.sh --container` |
| `curl`か`wget` | `install.sh --container`がReleaseのtar.gzと`SHA256SUMS`を取る。基本のimageが持たないことがあるので、Dockerfileで入れる |
| CA証明書のバンドル。Debianなら`ca-certificates` | `install.sh --container`のHTTPSでのダウンロードの検証。基本のimageが持たないことがあるので、Dockerfileで入れる |
| `sha256sum`、`tar`、`mktemp`、`install`、`mv`、`rm`、`id`、`uname` | `install.sh --container`。Debian、Ubuntu、Alpineの基本のimageは持つ |
| `git` | `internal`の各動詞。2.36以上。`git worktree list --porcelain -z`を使うためである |
| `gh` | `internal ref`と、`gh`のshimが実行する本来の`gh` |
| `tmux` | `open`が起動するセッション |
| `remoteUser`のアカウント | controlが`remoteUser`を書くとき、そのアカウント。書かなければdevcontainerの既定のユーザー |
| ホストの利用者と同じUIDにできること | 同じUIDの別のアカウントがあると、devcontainer CLIはUIDを合わせない。たとえば`ubuntu:24.04`はUID 1000の`ubuntu`を持つので、Dockerfileで消す |

コンテナの中のwdは、`internal up`で`git`と`gh`と`tmux`があることと、`git`のバージョンを確かめる。`/bin/sh`と`remoteUser`のアカウントは確かめない。

## バージョンの対応と未公開の検出

| もの | 値 | 例 |
| --- | --- | --- |
| wdのGitHub Releaseのタグ | `v<バージョン>` | `v2.0.0`、`v2.1.0-rc.1` |
| wdのバージョン | タグから先頭の`v`を除いたもの。semverで、`+`のビルドメタデータは付けない | `2.0.0`、`2.1.0-rc.1` |
| ホストのwdのバージョン | Releaseの実行ファイルに埋め込む。`wd --version`がバージョンの文字列だけを標準出力に1行で出し、0で終わる | `2.0.0` |
| wdのfeatureの`version`option | `v`を付けたwdのバージョン。Releaseのタグと同じ | `v2.0.0` |
| 生成物が指すwdのバージョン | 生成したホストのwdのバージョン。wdのfeatureの`version`optionに書く | `v2.0.0` |
| wdのfeatureの参照のバージョン | wdの実行ファイルが持つ表。wdのバージョンとは別に動く | `2.0.0` |

wdのバージョンは、生成物を書いたホストの実行ファイルと、コンテナに入る実行ファイルで同じである。コンテナの中の`/usr/local/wd/wd --version`は、生成物を書いたホストの実行ファイルと同じバージョンを出す。ホストのwdのインストールの手順はrunbookにある。

### Releaseの配布物

wdのリポのReleaseは、公開の時点でファイルとタグが固定される変更不能なReleaseである。公開した後に誤りが見つかれば、次のバージョンで出す。配布物は次の3つである。名前にバージョンは入れない。Releaseのダウンロードの場所がタグを持つためである。

| ファイル | 中身 |
| --- | --- |
| `wd-linux-x86_64.tar.gz` | 最上位のディレクトリ`wd-linux-x86_64/`が1つだけあり、その中に`wd`、`LICENSE`、`THIRD-PARTY-NOTICES.txt`、`COPYRIGHT-rust-library.html`を持つ。`wd`は実行ファイル、残りの3つはライセンスの表示である |
| `SHA256SUMS` | 配布物のチェックサム |
| `install.sh` | インストーラ。自分のバージョンが埋め込んである。引数が無ければホストに、`--container`ならコンテナに入れる。コンテナに入れるときに行うことはfeatureとバージョンの節の`install.sh --container`が行うことを見る |

Releaseに添付するだけで、リリースの作業はレジストリに書き込まない。

### 未公開の検出

`up`と`up --check`の前提検査で、wdのReleaseと、wdのfeatureと対応表の全エージェントのfeatureの参照を確かめる。前提検査の位置は前提検査の節を見る。`open`は確かめない。

wdのReleaseは、`https://github.com/shokkunrf/wd/releases/download/v<バージョン>/install.sh`を、トークンを付けずにリダイレクトをたどって取得し、最後の応答で確かめる。wdのfeatureが取るものと同じである。wdのfeatureとエージェントのfeatureは、同じ方法で、`ghcr.io`に対する`/v2/<名前空間>/<id>/manifests/<バージョン>`の取得で確かめる。wdのfeatureなら`/v2/shokkunrf/devcontainer-features/wd/manifests/<バージョン>`、`claude`なら`/v2/shokkunrf/devcontainer-features/claude-code/manifests/<バージョン>`である。`<バージョン>`はwdの実行ファイルが持つ表のものである。

| 応答 | 扱い |
| --- | --- |
| 200 | 公開済み。進む |
| 404 | 未公開。wdのReleaseなら「wdのReleaseが公開されていない: v<バージョン>」、featureなら「featureが公開されていない: <参照>」と、タグか参照を示してエラーにする |
| それ以外、届かない | wdのReleaseなら「GitHubに届かない: v<バージョン>」、featureなら「レジストリに届かない: <参照>」というエラーにする |

エラーにするときの対処は、wdのReleaseなら、Releaseを出すか、公開済みのバージョンのwdをホストに入れること、featureなら、wdの別のバージョンをホストに入れることである。前提検査は他の項目と一緒に全件集めてから報告する。

ホストのwdを別のバージョンに入れ替えると、生成物のwdのfeatureの`version`optionが変わる。次の`up`は既存のコンテナとの不一致としてエラーにし、`down`してから`up`を案内する。エラーはエラーの一覧の節を見る。

### pre-releaseでの開発の反復

wd自身の開発では、コンテナの中の実行ファイルの変更は公開が先である。

| 手順 | すること |
| --- | --- |
| 準備 | runbookの試し用のcontrolリポの節の1から4で、試し用のcontrolリポを用意する |
| 反復1 | pre-releaseのReleaseを出す。タグは`v<バージョン>-<pre-releaseの識別子>`、例は`v2.1.0-rc.1`。Releaseは変更不能なので、同じタグを出し直さず、識別子を変えて出す |
| 反復2 | そのバージョンのwdを、`PATH`に無い場所に入れる。入れる先のディレクトリを先に作り、`install.sh`の`WD_INSTALL_DIR`で指す |
| 反復3 | 反復2で入れた実行ファイルをフルパスで指して打つ。初回は、普段と同じrootで`up <試し用のリポのURL> --identity <キー> --name <試し用の呼び名>`を打つ。試し用の呼び名は普段の呼び名と違うものにする。同じrootで、1つの呼び名は1つのworkspaceにしか使えないためである。2回目からは、試し用の呼び名に`down`と`up`を打つ。続けて`open`を打つ |

変更のたびに反復1から3を繰り返す。pre-releaseのバージョンがReleaseとして積み上がることは受け入れる。普段のworkspaceはホストのwdで扱い、試す版の実行ファイルでは`up`しない。試す版で`up`すると、生成物のwdのバージョンが変わり、再作成が要るためである。

- 試す版が`PATH`で前にあると、普段の`wd`まで試す版になる。`PATH`に無い場所に入れるのはそのためである。
- 試し用の呼び名への`open`も試す版で打つ。`open`はバージョンを確かめずに、コンテナの中のwdを呼ぶためである。
- `up <URL>`はroot内の全workspaceの記録を読み、1つでも読めなければエラーにする。試す版が記録の書式を変えるときは、試し用のworkspaceがあるうちは普段の`wd up <URL>`がエラーになり、試す版の最初の`up <URL>`も普段のworkspaceの記録を読めずにエラーになる。後者のときは、この手順では試せない。
- 試し終えたら、試す版の実行ファイルで`down`し、runbookの試し用のcontrolリポの節の6の`rm -rf`と、7と8で後始末する。
- 発行サービスは普段の版のまま動く。発行サービスの変更はこの手順では試せない。

## ポート帯

ポート帯は全instanceに割り当てる。ポートを使うかどうかをworkspace.yamlで宣言するキーは無い。割り当てと排他は`wd internal open`がコンテナの中で行い、ホストは関与しない。検査の範囲は同じworkspaceの中だけである。コンテナごとにネットワークが分かれ、wdはホストにポートを公開しないので、他のworkspaceとの競合とホストの競合は扱わない。

| 項目 | 値 |
| --- | --- |
| 開始番号 | 10000から100刻み。10000、10100、10200の順 |
| 幅 | 100。帯は開始番号から開始番号に99を足したポートまで |
| 開始番号の上限 | 32600。空きが無ければ「ポート帯が尽きた」というエラーにする |
| ロック | `/workspaces/<name>/.wd/port.lock`。順番待ちの排他にだけ使い、中身は持たない |
| 記録 | instanceの`instance.lock`の`port_base`に開始番号を書く。キーはinstanceの名前とブランチの節を見る |

| 順 | すること |
| --- | --- |
| 1 | `.wd/`が無ければ作り、`.wd/port.lock`を排他ロックする。ロックは手順5まで保つ |
| 2 | `instances/*/instance.lock`の`port_base`を集める |
| 3 | 10000から100刻みで、2に無い最小の開始番号を候補にする |
| 4 | 候補の帯の100個のポートに、コンテナの中でLISTEN中のTCPポートが1つでもあれば、次の開始番号を候補にして4を繰り返す。LISTENの実測はLinuxの`/proc/net/tcp`と`/proc/net/tcp6`で行う |
| 5 | 新しいinstanceの`instance.lock`に`port_base`を書き、ロックを外す |

既存のinstanceを開き直すときは割り当てない。instanceを消せば`instance.lock`も消えるので、その帯は次の割り当てで再利用する。帯の中のどのポートを何に使うかはwdが定めない。workspaceのシステムの側が`port_base`からの決まった差で決める。`.wd/`はコンテナ所有で、ホストは読まない。

## コンテナの中のwd

コンテナの中で動くwdは、wdのfeatureが入れる`install.sh --container`が`/usr/local/wd/wd`に置く実行ファイルである。バージョンは生成物を書いたホストの実行ファイルと同じで、バージョンの対応はバージョンの対応と未公開の検出の節を見る。ホストはこの実行ファイルを`devcontainer exec`で、PATHに頼らず絶対パスで呼ぶ。呼び方は次の1つだけである。

```
devcontainer exec --workspace-folder $WD_ROOT/workspaces/<呼び名> --config $WD_ROOT/workspaces/<呼び名>/.devcontainer/devcontainer.json -- /usr/local/wd/wd internal <動詞> <引数…>
```

`wd internal`は隠しコマンドで、`--help`に出ない。動くのは環境変数`WD_WORKSPACE`があり、値が名前の書式に合うときだけである。無ければ「コンテナの中で実行する」というエラーにする。基準のディレクトリは`/workspaces/$WD_WORKSPACE`で固定する。`$WD_ROOT`と`~/.config/wd`は読まない。書くのは基準のディレクトリの下だけで、`.devcontainer/`は読み取り専用なので書けない。実行場所の判定は実行場所の節を見る。

### ホストとの間で渡るものはデータ

- ホストが渡す引数は、`internal`にとってデータである。動詞ごとの書式で検査し、合わなければ引数を示してエラーにする。引数をコマンド名にせず、シェルの文字列に埋め込まない。
- `internal`が返すものは、ホストにとってデータである。ホストがそれを使うのは3つに限る。コンテナの削除を進めるかやめるかの判断、コンテナの中で実行するコマンドの引数、形式を検査したうえでの表示。ホストのファイルへの書き込み、生成物の内容、ホストで実行するコマンドの選択には使わない。
- 標準出力はデータ、標準エラーは表示する文である。終了コードは0と1だけで、行うことを終えれば0、それ以外は1。ホストは標準出力も標準エラーも引用ブロックで表示する。書式は終了コードと出力の節のコンテナ由来の文字列を見る。ホストの案内文にコンテナ由来の文字列を埋め込まない。
- `internal`の結果が守るのは、正常に動いているときにagent自身の作業を取りこぼさないことだけである。ホストの安全の根拠にしない。

### 引数の書式

| 引数 | 書式 |
| --- | --- |
| `<name>`、`<instance名>`、`<リポ名>` | 名前の書式。呼び名の節を見る |
| `<SHA>` | 40桁の16進数 |
| `<URL>` | URLの2つの書式のどちらか。workspace.yamlの節を見る |
| `<purpose>` | 1文字以上200文字以下。制御文字と改行を含まない |
| `<リポ名>=pr:<N>` | `<リポ名>`は名前の書式、`<N>`は`[1-9][0-9]*` |

### 動詞の一覧

| 動詞 | 呼ぶホストのコマンド | 行うこと |
| --- | --- | --- |
| `internal up <name> <SHA> <controlのリポ名> <controlのURL>` | `up`の手順12 | ツールを確かめ、全リポの共有bareを作りfetchし、`core.hooksPath`を設定し、既存のinstanceにworktreeを足し、repos[]から外れたリポを除く |
| `internal check [<リポ名>…]` | `up`の手順10、`down` | dirtyと未push、発行ソケットが無効になっていること、instance.lockに無い帯のLISTENを調べて報告する。何も変えない |
| `internal ref <リポ名> <N>` | `open` | IssueかPRの種別と題名を返す |
| `internal open <instance名> <purpose> [<リポ名>=pr:<N>…]` | `open` | instanceのworktreeとファイルを作る |
| `internal close <instance名> [--force]` | `close` | instanceを検査し、退避し、worktreeを外し、消す |
| `internal credential <操作>` | 無い。gitが、`credential.helper`の値の`/usr/local/wd/wd internal credential`として呼ぶ | gitのcredential helperとして答える。`<操作>`は`get`、`store`、`erase`のどれか。`gh`のshimとcredential helperの小節を見る |
| `internal gh [<引数>…]` | 無い。`/usr/local/wd/gh`が呼ぶ | トークンを`GH_TOKEN`に載せて本来の`gh`を実行する。同じ小節を見る |
| `internal pre-push <remote> <url>` | 無い。`hooks/pre-push`が呼ぶ | 保護ブランチへのpushを拒む |

`internal credential`と`internal gh`と`internal pre-push`は、人が打つものではない。`internal credential`はgitが、`internal gh`と`internal pre-push`は`/usr/local/wd/`の補助のshellが呼ぶ。

### `internal up`

行う順は次のとおりである。途中でエラーになれば終了1で、それまでに変えたものは戻さない。次の`internal up`がやり直す。

1. 引数を書式で検査する。`<name>`が`WD_WORKSPACE`と違えば両方を表示してエラーにする。
2. `git`と`gh`と`tmux`が実行できることを、`PATH`を探して、実行できるファイルがあることを確かめる。`gh`は、`PATH`から`/usr/local/wd`を除いて探す。`gh`のshimではなく本来のツールを確かめるためである。無いものを全部挙げて「imageに要るツールが無い」というエラーにする。ツールの一覧はfeatureとバージョンの節のimageに要るものを見る。続けて`git --version`が示すバージョンが2.36以上であることを確かめ、古ければ見つけたバージョンを表示して「コンテナのgitが古い」というエラーにする。
3. 発行ソケット`/wd/token.sock`に接続を試す。失敗すれば「発行ソケットが無効になっている。`down`してから`up`」というエラーにする。
4. controlのbare `repos/<controlのリポ名>.git`を揃える。無ければ`git init --bare`と`git remote add origin <controlのURL>`で作る。あれば`remote.origin.url`の識別子が`<controlのURL>`の識別子と一致することを確かめる。無いか違えば、下のoriginの直し方による。
5. controlのbareで`git fetch --prune origin`と`git remote set-head origin -a`を打つ。fetchが失敗すればURLを示して「originに届かない」というエラーにする。
6. `<SHA>`がcontrolのbareにあることを`git cat-file -e <SHA>^{commit}`で確かめる。無ければ「originとホストのcontrolのコピーが一致していない。ホストで`wd up`をやり直す」というエラーにする。
7. `<SHA>:workspace.yaml`を読む。`git ls-tree <SHA> -- workspace.yaml`でmodeが`100644`であることを確かめ、`git cat-file blob <SHA>:workspace.yaml`で読み、`validate`を通す。通らなければエラーにする。workspace.yamlの`name`が`<name>`と、`control:`が`<controlのリポ名>`と、`control:`が指すrepos[]の`url`の識別子が`<controlのURL>`の識別子と一致することを確かめ、違えば両方を表示してエラーにする。一致しない引数でcontrolのbareを除去の対象にしないためである。
8. 除去の対象を決める。`repos/`直下の`<リポ名>.git`のうち、読んだworkspace.yamlのrepos[]に名前が無いものが対象である。`.git`を除いた名前が名前の書式に合わないエントリと、`.git`で終わらないエントリは触らず、名前を表示して続ける。対象があれば、`internal check <対象のリポ名…>`と同じ検査を行い、`dirty`か`unpushed`が1件でもあれば「退避されていない作業がある」と表示してエラーにする。
9. repos[]の各リポについて`repos/<リポ名>.git`を揃える。無ければ`git init --bare`と`git remote add origin <url>`で作る。あれば`remote.origin.url`の識別子が`url`の識別子と一致することを確かめる。無いか違えば、下のoriginの直し方による。`git fetch --prune origin`と`git remote set-head origin -a`を打つ。fetchが失敗すればリポ名を表示してエラーにする。`git config core.hooksPath /usr/local/wd/hooks`を書く。
10. 既存のinstanceにworktreeを足す。`instances/`直下の各ディレクトリについてinstance.lockを読み、repos[]のリポで`sha:`に無いものにworktreeを作る。基点はdefault_refの`origin/<branch>`で、作り方は`internal open`の手順4と同じである。instance.lockの`sha:`にそのリポの基点のSHAを足す。書式に合わない名前のエントリと、instance.lockが読めないエントリは触らず、名前を表示して続ける。
11. 除去の対象のリポについて、各instanceの`repos/<リポ名>/`を`git worktree remove`で外し、`git worktree prune`を打ち、instance.lockの`sha:`からそのリポのエントリを消し、`refs:`にあれば消し、`repos/<リポ名>.git`を消す。
12. 読んだworkspace.yamlを`.wd/workspace.yaml`にコピーする。`internal open`はこれを読む。

手順4と手順9で、bareの`remote.origin.url`が無いか識別子が違うとき、bareの`git worktree list --porcelain`にbare自身のほかのworktreeが無ければ、`git remote set-url origin <URL>`（無ければ`git remote add origin <URL>`）で直し、直したことをリポ名と両方の識別子で表示して進む。続く`git fetch --prune origin`が古いoriginの追跡refを消す。worktreeが1つでもあれば、リポ名と両方の識別子を表示してエラーにする。新しいURLが同じリポの新しい名前か別のリポかをwdは見分けられず、別のリポなら、古いリポのcommitが未pushと判定されて別のリポへpushされうるためである。

除去の対象のbareを消す前に、手順8と、bareを消す直前の2回、そのbareの`git worktree list --porcelain`を読み、bare自身のほかにworktreeが残っていれば消さずにエラーにし、そのパスを示す。instance.lockが読めずに飛ばしたinstanceや、`instances/`の外のworktreeを壊さないためである。消す直前には未pushの検査もやり直す。bareは、bareに見えない名前に変えてから消す。消す途中で中断しても、次の`internal up`がbareと取り違えずに消し終える。

dirtyの検査は`git status --porcelain --untracked-files=all --ignore-submodules=none`と`git ls-files --others --exclude-per-directory=.gitignore`で行い、利用者やbareのgitの設定でuntrackedのファイルが隠れないようにする。後者は、利用者の`core.excludesFile`とbareの`info/exclude`を使わず、リポの`.gitignore`だけで除いたuntrackedのファイルを出す。リポの`.gitignore`が無視するファイルはdirtyに数えず、worktreeを外すと一緒に消える。worktreeを作るときは追跡の設定を付けず、作ったブランチのupstreamを既定ブランチにしない。手順10で、worktreeを作ったのにinstance.lockに書く前に中断したときは、次の`internal up`が、そのパスがそのbareの同じブランチのworktreeであることを確かめてinstance.lockに書く。

`internal`の各動詞のエラーは、見出しの1行の後の詳細を15行までにし、超えた分は数で示す。ホストは`devcontainer exec`の出力を、ツールのログとして最後の20行で示すので、見出しが切れないようにするためである。

bareのfetch refspecは`+refs/heads/*:refs/remotes/origin/*`だけで、controlのコピーと同じである。PRのrefはrefspecに入れない。部分cloneは使わず、`--filter`は付けない。

`core.hooksPath`で設定するhookはpre-pushだけである。本体は`install.sh --container`が置く`/usr/local/wd/hooks/pre-push`に1つだけあり、bareの`hooks/`にはコピーしない。各bareのconfigに書いた`core.hooksPath`で、そのbareの全worktreeからのpushで動く。書くのは`internal up`のたびで、`git config`1回で冪等である。hookは保護ブランチへの直接pushを拒む。保護ブランチはそのbareの`origin/HEAD`が指すブランチである。

### `internal check`

- 対象は、引数が無ければ`repos/`直下の全bare、あればそのリポだけである。bareが無いリポ名は何も調べない。
- dirtyは、instanceのworktreeで、`internal up`の節のdirtyの検査の2つの命令のどちらかが1行でも出すことである。untrackedのファイルを含み、リポの`.gitignore`が無視するファイルは含まない。
- 未pushは、bareにあるcommitのうち、originのどのrefからも、各instanceのinstance.lockに記録した基点のSHAからも届かないものがあることである。ブランチ、全worktreeのHEAD、stashを含む。命令はbareごとに`git --git-dir=repos/<リポ名>.git rev-list --all --not --remotes=origin <そのリポの全instance.lockのSHA>`の1つで、1行でも出れば未pushである。
- 発行ソケット`/wd/token.sock`に接続を試す。
- 開始番号が10000から32600の帯のうち、どのinstance.lockの`port_base`でもない帯に、コンテナの中でLISTEN中のTCPポートがあるかを見る。LISTENの実測はポート帯の節と同じで、`/proc/net/tcp`と`/proc/net/tcp6`で行う。
- 何も変えない。fetchもしない。
- 出力は標準出力に1行1件で、書式は次の4つだけである。何も無ければ空である。

| 行 | 意味 |
| --- | --- |
| `dirty <リポ名> <instance名>` | そのinstanceのそのリポのworktreeがdirty |
| `unpushed <リポ名>` | そのリポのbareに未pushのcommitがある |
| `socket` | 発行ソケットに接続できない |
| `listen <ポート>` | どのinstance.lockの`port_base`でもない帯のそのポートがLISTEN中。1ポート1行 |

- 終了コードは、検査を終えれば件数によらず0、検査を終えられなければ1である。ホストは、この書式に合わない行があるときと終了1のときを「dirtyと未pushは不明」として扱う。

### `internal ref`

- `repos/<リポ名>.git`の`remote.origin.url`から`<owner>/<repo>`を取り、コンテナの中の資格情報で`gh api repos/<owner>/<repo>/issues/<N>`を読む。Issue APIはPRも返し、応答に`pull_request`があればPR、無ければIssueである。
- 標準出力の1行目に種別`issue`か`pr`、2行目に題名を出す。
- 番号が無ければ、リポ名と番号を示してエラーにする。

### `internal open`

行う順は次のとおりである。途中でエラーになったときは、作ったworktreeを外し、`instances/<instance名>/`を消してからエラーにする。

1. 引数を書式で検査する。`.wd/workspace.yaml`が無ければ「`wd up`が終わっていない。ホストで`wd up`」というエラーにする。`<リポ名>=pr:<N>`の`<リポ名>`はrepos[]にあること。
2. `instances/<instance名>/`があれば、引数の`<リポ名>=pr:<N>`の組がinstance.lockの`refs`と同じであることを確かめ、違えば両方を表示してエラーにする。同じなら何も変えずに終了0である。fetchもworktreeの移動もinstance.lockの書き換えもしない。instance.lockが読めなければinstance名を表示してエラーにする。
3. controlのbareを含む全リポのbareで`git fetch --prune origin`を打つ。`<リポ名>=pr:<N>`のあるリポでは`git fetch origin refs/pull/<N>/head`を打ち、FETCH_HEADのSHAを基点にする。fetchが失敗すればリポ名を表示して「originに届かない」というエラーにする。ホストのcontrolのコピーはfetchしない。
4. リポごとにworktreeを`instances/<instance名>/repos/<リポ名>/`に作る。基点はinstanceの名前とブランチの節の表に従う。bareにローカルの`wt/<instance名>`が無ければ`git worktree add -b wt/<instance名> <path> <基点>`。残っていて`git merge-base --is-ancestor wt/<instance名> <基点>`が真なら、`git update-ref refs/heads/wt/<instance名> <基点> <検査したときの先頭>`で基点に合わせて切り直してから`git worktree add <path> wt/<instance名>`。検査の後にブランチが動いていれば`update-ref`が失敗してエラーになるので、検査していないcommitを捨てない。偽なら、リポ名とブランチ名を表示して「originに無いcommitを持つブランチが残っている」というエラーにする。
5. ポート帯を割り当てる。手順と上限と文言はポート帯の節を見る。
6. ファイルを書く。instance.lock、CLAUDE.md、`.claude/`、空のNOTES.md、空の`artifacts/`である。CLAUDE.mdと`.claude/`はwdの実行ファイルが持つ雛形から作り、雛形に埋めるのはinstance名、purpose、リポ名とそのブランチである。`.claude/skills/`には実行ファイルが持つスキルを書く。purposeはCLAUDE.mdにだけ書き、他のファイルには残さない。hookはbareの`core.hooksPath`で設定してあるので、instanceごとには置かない。

### `internal close`

行う順は次のとおりである。途中でエラーになれば終了1で、それまでに外したworktreeは戻さず、`instances/<instance名>/`は消さない。次の`internal close`がやり直す。

1. `instances/<instance名>/`が無ければinstance名を表示してエラーにする。
2. `--force`が無ければ検査する。dirtyの判定は`internal check`と同じである。未pushは、そのinstanceの各worktreeのHEADから届くcommitのうち、originのどのrefからも、instance.lockの基点のSHAからも届かないものがあることで、命令はworktreeごとに`git rev-list HEAD --not --remotes=origin <lockのSHA>`である。1件でもあれば、`internal check`と同じ書式の行を標準出力に出し、「退避されていない作業がある」というエラーにする。
3. 退避する。中身は未決。shokkunrf/autopilot-sandbox#49で決める。`--force`のときの退避も未決。shokkunrf/autopilot-sandbox#49で決める。
4. tmuxのセッション`wd-<instance名>`があれば`tmux kill-session -t wd-<instance名>`で終える。
5. 各リポのworktreeを`git worktree remove`で外し、`git worktree prune`を打つ。`--force`では`git worktree remove --force`にする。
6. `wt/<instance名>`ブランチを消すかどうかは未決。shokkunrf/autopilot-sandbox#49で決める。
7. `instances/<instance名>/`を消す。

## instanceの名前とブランチ

### 名前の導出表

instance名はホストが引数と種別から導く。コンテナが返した名前は使わない。導いた名前が名前の書式に合わなければ、名前を表示してエラーにする。切り詰めない。予約語は無い。controlも部品も同じ規則である。

| `open`の引数 | `refs` | instance名 | purpose |
| --- | --- | --- | --- |
| `<名前>` | 無し | その名前 | その名前 |
| `<リポ名>#<N>`がIssue | 無し | `<リポ名>-<N>`。例は`sandbox-60` | Issueの題名 |
| `<リポ名>#<N>`がPR | `<リポ名>`が`pr:<N>` | `<リポ名>-<N>`。例は`wd-16`。IssueかPRかで書式を変えない。GitHubの番号はIssueとPRで1つの連番なので同じ番号は無い | PRの題名 |
| 別々のリポのPRを複数 | 各PRの`<リポ名>`が`pr:<N>` | `<リポ名>-<N>`をリポ名順に`-`で連結する。例は`sandbox-12-wd-16` | リポ名順に各PRの題名を空白1つで連結する |

名前を与えたときは導出しない。名前と`<リポ名>#<N>`は併用できない。purposeは題名から制御文字と改行を除き、200文字で切ったものである。

同じ名前のinstanceを開き直すときは、要求した`refs`がinstance.lockの`refs`と同じならセッションを開き直し、違えば両方を表示してエラーにする。

### ブランチと基点

instanceは1つの名前で、全リポに`wt/<instance名>`を切る。どのリポを編集するかを名前で限定しない。基点は`internal open`がfetchした後に決める。

| リポ | ブランチ | 基点 |
| --- | --- | --- |
| `refs`に無いリポ | `wt/<instance名>` | `origin/wt/<instance名>`があればそれ。無ければdefault_refの`origin/<branch>` |
| `refs`にあるリポ | `wt/<instance名>` | `refs/pull/<N>/head`のcommit |

`origin/wt/<instance名>`があるときは、そこから続きを始める。bareにローカルの`wt/<instance名>`が残っていても基点は変えず、基点に含まれていれば基点に合わせて切り直し、基点に無いcommitを持っていればエラーにする。命令は`internal open`を見る。

instanceの中のcheckoutは`instances/<instance名>/repos/<リポ名>/`で、controlも`repos/<controlのリポ名>/`である。スキルは`.wd/workspace.yaml`の`control:`でcontrolの書く先を知る。

### controlが持つ規約とテンプレート

ADRの規約とtopicのテンプレートはworkspaceごとに決めるので、スキルの中には書かず、controlに置く。スキルは、controlの`origin/HEAD`が指すcommitから読む。controlに置くのは次の2つである。無ければ、それを読むスキルはADRやIssueを書かず、どうするかユーザーに確かめる。

| パス | 中身 | 読むスキル |
| --- | --- | --- |
| `docs/adr/README.md` | ADRの規約とテンプレート。番号の付け方を必ず書く | adr、conclude |
| `.github/ISSUE_TEMPLATE/topic.md` | topicのIssueの本文のテンプレートと、Issueに付けるラベル。GitHubのIssueテンプレートの形式で書き、人がGitHubの画面から起票するときにも使う。front matterの`labels`に付けるラベルを書く | topic、conclude |

### instance.lock

`instances/<instance名>/`にあり、`internal open`が書く。ホストは開かない。instanceの記録はこのファイルだけである。`internal open`は`set`の出力の書式で書き出し、読むときは受け付けるYAMLの書式で読む。値の書式はworkspace.yamlの節の値の書式の表を見る。

instance.lockのキーは次の4つである。

| キー | 値 |
| --- | --- |
| `created_at` | 作成時刻。UTCのISO 8601。例は`2026-09-30T12:34:56Z` |
| `port_base` | 割り当てたポート帯の開始番号 |
| `refs` | キーはrepos[]の`name`、値は`pr:<N>`。PRを指したリポだけを書く。PRを指したリポが無ければ`refs`は書かない |
| `sha` | キーはrepos[]の`name`、値は作成時の基点のcommitの40桁のSHA。全リポを持つ |

```yaml
created_at: 2026-09-30T12:34:56Z
port_base: 10000
refs:
  wd: pr:16
sha:
  sandbox: 0123456789abcdef0123456789abcdef01234567
  wd: 89abcdef0123456789abcdef0123456789abcdef
```

`sha`の値は未pushの検査で基点として使う。`internal up`がworktreeを足すと`sha`にエントリが増え、リポを除くと`sha`と`refs`からエントリが減る。

## open

`wd open <呼び名> <instance名 | <リポ名>#<N>…>`はinstanceを作り、セッションを開く。`up`を呼ばず、controlのコピーをfetchしない。workspace.yamlの変更を取り込むのは`up`だけで、続けて打つときは`wd up <呼び名> && wd open <呼び名> <instance名>`と打つ。ホストは`instances/`に書かない。

### 引数

第1引数は呼び名である。URLの2つの書式のどちらかに合えば「呼び名で指す」というエラーにする。名前の書式に合わなければ引数を示してエラーにする。`--name`と`--identity`は受けない。

第2引数以降は次の4種類だけを受ける。`<リポ名>#<N>`の`<リポ名>`は生成物の記録にあるrepos[]の名前のどれか、`<N>`は`[1-9][0-9]*`である。

| 種類 | 例 |
| --- | --- |
| 名前1つ | `wd open autopilot notify-queue` |
| Issue1つ | `wd open autopilot sandbox#60` |
| PR1つ | `wd open autopilot wd#16` |
| 別々のリポのPRを複数 | `wd open autopilot sandbox#12 wd#16` |

次の組み合わせは引数を示してエラーにする。

| 組み合わせ | エラーにする理由 |
| --- | --- |
| 引数が無い | 名前か参照が要る |
| 名前と`<リポ名>#<N>`の併用 | 名前を与えたときは導出しない |
| Issueを2つ以上 | instanceの名前は1つ |
| IssueとPRの混在 | 名前の導出表に無い |
| 同じリポのPRを2つ以上 | `refs`のキーはリポ名で1つ |
| `<リポ名>`がrepos[]に無い | そのリポはworkspaceに無い |

### `open`がエラーになる条件

順に確かめ、最初に該当したものでエラーになる。

| 条件 | 表示すること |
| --- | --- |
| `$WD_ROOT/workspaces/<呼び名>/`が無い | 「実体化されていない。先に`wd up <URL> --identity <キー>`」 |
| 生成物の記録が無いか検査を通らない | 「記録なし」。`down`してからディレクトリを手で消し、`up <URL>`で作り直すことを案内する |
| project `wd-<呼び名>`に、ラベルが一致する稼働中のコンテナが無い。ラベルの照合は生成物の記録項目の節の自分のrootの照合を見る | 「稼働中のコンテナが無い。先に`wd up <呼び名>`」。自動では起動しない |
| コンテナの中で`devcontainer exec`で呼んだ`claude auth status`が0以外で終わる | 「Claudeにログインしていない」とログインのコマンド行`devcontainer exec --workspace-folder $WD_ROOT/workspaces/<呼び名> --config $WD_ROOT/workspaces/<呼び名>/.devcontainer/devcontainer.json -- claude auth login` |
| `internal ref`が終了1 | その出力を引用ブロックで表示し、リポ名と番号を表示してエラーにする |
| `internal ref`の種別が`issue`にも`pr`にも一致しない | 種別を表示してエラーにする |
| 導いたinstance名が名前の書式に合わない | 名前を表示してエラーにする |
| `internal open`が終了1 | その出力を引用ブロックで表示してエラーにする |

ログイン用のwdのコマンドは無い。ログインは、人がホストで上のコマンド行を打って行う。手順はrunbookに書く。ホストは`.wd/claude/`を作らず、読まず、検査しないので、ログインの状態は稼働中のコンテナの中でしか確かめられない。

記録の読み方と`.devcontainer/`の検査はホストが読むパスの一覧と検証の節を見る。

### 題名の読み取り

`<リポ名>#<N>`ごとに、コンテナの中で`internal ref <リポ名> <N>`を呼ぶ。ホストに人の`gh`のログインは要らない。受け取るのは種別と題名だけである。種別は`issue`か`pr`のどちらかに一致しなければエラーにする。題名は制御文字と改行を除き200文字で切ってpurposeにする。purposeは`internal open`の引数と表示にだけ使い、ホストのファイルにも生成物にも書かない。

### instanceの作成

instance名、purpose、refsを名前の導出表で決め、コンテナの中で`internal open <instance名> <purpose> [<リポ名>=pr:<N>…]`を呼ぶ。instance.lock、CLAUDE.md、`.claude/`、NOTES.md、`artifacts/`、worktree、ポート帯の割り当ては、すべて`internal open`がコンテナの中で行う。既存のinstanceでは、要求したrefsがinstance.lockの`refs`と同じなら`internal open`は何も変えず、セッションの起動に進む。違えば`internal open`が両方を表示してエラーにする。

### セッションの起動

tmuxとclaudeの起動は`devcontainer exec`で行う。セッション名は`wd-<instance名>`、作業ディレクトリは`/workspaces/<name>/instances/<instance名>`である。`<name>`は生成物の記録にあるworkspace.yamlの`name`である。

1. `tmux has-session -t =wd-<instance名>`でセッションがあれば「既に起動済み」と表示し、接続のコマンド行を標準エラーに出して終了0。
2. 無ければ`tmux new-session -d -x 250 -y 50 -s wd-<instance名> -c /workspaces/<name>/instances/<instance名> claude --continue --remote-control --name <name>/<instance名>`で起動する。画面の幅を広く取るのは、信頼の確認のパスと接続URLが折り返されないようにするためである。`--continue`は、そのinstanceの作業ディレクトリの最後の会話を続ける（ADR-0036）。起動した直後の画面の読み取りで、セッションが消えていれば、`--continue`を外した同じコマンド行で1回だけ起動し直し、新しい会話で始める。会話がまだ無いinstanceでは、`--continue`が続ける会話を見つけられずにclaudeが終わるためである。起動し直したセッションも消えれば、最後に読んだ画面の末尾を引用ブロックで表示してエラーにする。
3. claudeがテーマ選択などのログイン後の初回画面を出せば、`open`が既定のまま進める。進められなければ画面の末尾を引用ブロックで表示し、接続のコマンド行を案内してエラーにする。
4. claudeがフォルダを信頼するかの確認を出せば、`open`が信頼すると答える。答えるのは、画面が示す作業ディレクトリがそのinstanceのディレクトリで、選択肢が信頼の選択肢のときだけである。答えられなければ接続のコマンド行を案内してエラーにする。
5. 画面に出た文字列のうち、`https://claude.ai/code/[A-Za-z0-9_-]+`に一致するものだけを接続URLとして表示する。一致するものが無ければ、画面の末尾を引用ブロックで表示する。
6. 端末からの接続のコマンド行`devcontainer exec --workspace-folder $WD_ROOT/workspaces/<呼び名> --config $WD_ROOT/workspaces/<呼び名>/.devcontainer/devcontainer.json -- tmux attach -t '=wd-<instance名>'`を標準エラーに出して終わる。`=`はセッション名の完全一致で、tmuxが前方一致で別のinstanceのセッションを選ばないようにするためである。案内するほかのtmuxのコマンド行も同じにする。

## close

`wd close <呼び名> <instance名> [--force]`はセッションを終え、退避し、worktreeを外し、instanceを消す。git部分とinstanceの削除は`internal close`がコンテナの中で行い、ホストは`instances/`に書かない。

### `close`がエラーになる条件

| 条件 | 表示すること |
| --- | --- |
| 第1引数がURLの2つの書式のどちらかに合う | 「呼び名で指す」 |
| 引数が名前の書式に合わない | 引数を示す |
| `$WD_ROOT/workspaces/<呼び名>/`が無い | 「実体化されていない。先に`wd up <URL> --identity <キー>`」 |
| 生成物の記録が無いか検査を通らない | 「記録なし」。`down`してからディレクトリを手で消し、`up <URL>`で作り直すことを案内する |
| ラベルが一致する稼働中のコンテナが無い | 「稼働中のコンテナが無い。`wd up`で起動してから」。自動では起動しない。`--force`でも同じ文言でエラーになる |
| `internal close`が終了1 | その出力を引用ブロックで表示してエラーにする |

### `close`の順序

1. 呼び名と記録とコンテナを、`close`がエラーになる条件の順に確かめる。ラベルの照合の相手は`open`と同じである。
2. コンテナの中で`internal close <instance名>`を呼ぶ。`--force`があればそのまま渡す。dirtyと未pushの検査、退避、tmuxのセッションの終了、`git worktree remove`と`git worktree prune`、`instances/<instance名>/`の削除は、すべて`internal close`が行う。
3. 出力を引用ブロックで表示する。

退避の中身は未決。shokkunrf/autopilot-sandbox#49で決める。`--force`は検査を飛ばすが、instanceの削除はコンテナの中で行うので、稼働中のコンテナが無ければ`--force`でもエラーにする。

## workspaceをホストから消す

workspaceをホストから消すコマンドは無い。wdはworkspaceのディレクトリを消さない。`wd down <呼び名>`でコンテナとネットワークを消した後、人が`rm -rf $WD_ROOT/workspaces/<呼び名>`を打つ。docker composeの`down`と同じ考えで、プロジェクトのディレクトリは人が消す。

- 消す前に`down`が`internal check`を読み、dirtyと未pushの一覧を表示する。downの節を見る。
- controlのコピー`$WD_ROOT/controls/<host>/<owner>/<repo>.git`は残る。次の`up <URL>`が消して作り直す。二度と`up`しないなら手で消す。controlのコピーの節の使われていないcontrolのコピーを見る。
- Claude Codeのログインは`.wd/claude/`にあるので、ディレクトリと一緒に消える。サーバ側のトークンを失効させたいときは、`down`の前にコンテナの中で`claude auth logout`を打つ。
- コンテナのrootが作ったファイルが残っていて人の`rm -rf`が失敗する件は未決。shokkunrf/autopilot-sandbox#64で決める。
- controlのworkspace.yamlを消した後の閉じ方は同期の節を見る。

## ls

### 使い方と読むもの

使い方は`wd ls`と`wd ls <呼び名>`の2つである。ホスト専用で、何も書かない。originにもGitHubにも問い合わせず、手元のcontrolのコピーとdockerだけを読む。fetchしない。controlのコピーに対するgitの打ち方はcontrolのコピーの節のホストのgitの実行の仕方に従う。引数がURLなら「呼び名で指す」というエラーにする。

### `wd ls`

`$WD_ROOT/workspaces/`の直下を列挙し、1行に1つのworkspaceを標準出力に出す。列の区切りと見出し行の有無は実装で決める。エントリ名が名前の書式に合わないものは、「不正な名前」の1語だけの行にする。記録が無い行やcontrolのコピーが無い行があってもエラーにせず、全部を出して0で終わる。

| 列 | 出どころ | 値 |
| --- | --- | --- |
| 呼び名 | ディレクトリ名 | そのまま |
| name | 生成物の記録 | workspace.yamlの`name`。記録なしなら空 |
| control | controlのコピーの`remote.origin.url` | URL。controlのコピーなしなら記録の識別子の3成分`<host>/<owner>/<repo>`。記録なしなら空 |
| 名義 | 生成物の記録 | 名義台帳のキー。存在するコンテナの作成時の名義と違えば「再作成待ち」を添える。記録なしなら空 |
| コンテナ | project `wd-<呼び名>`のコンテナのラベル | 稼働中、停止、コンテナなし、別の場所 |
| workspace.yaml | controlのコピーの`origin/HEAD` | あり、originが空、`origin/HEAD`に無い、controlのコピーなし、記録なし |
| 最後のfetch | controlのコピーの`FETCH_HEAD`のmtime | 時刻。`FETCH_HEAD`が0バイトならその時刻に「fetch失敗」を添える。`FETCH_HEAD`が無ければ「未fetch」。controlのコピーなしと記録なしでは空 |

値の決め方は次のとおりである。

| 値 | 条件 |
| --- | --- |
| 記録なし | `.devcontainer/`が実ディレクトリでない、symlinkである、配下にsymlinkか、通常ファイルでも実ディレクトリでもないものがある、記録のラベルが無い、記録が「生成物の記録項目」の節の検査を通らない、のどれか |
| controlのコピーなし | 記録の識別子が指す`$WD_ROOT/controls/`のcontrolのコピーが無い |
| originが空 | controlのコピーの`refs/remotes/origin/`にrefが1本も無い |
| `origin/HEAD`に無い | refはあるが`origin/HEAD`が決まらない。または`origin/HEAD`の先頭にworkspace.yamlのエントリが無い |
| あり | `origin/HEAD`の先頭にworkspace.yamlのエントリがある。`ls`はvalidateを行わない |
| 稼働中、停止 | project `wd-<呼び名>`のコンテナがあり、ラベル`com.docker.compose.project.working_dir`が`$WD_ROOT/workspaces/<呼び名>/.devcontainer`と一致する。停止中のコンテナも含める |
| 別の場所 | project `wd-<呼び名>`のコンテナはあるが、ラベルが一致しない |
| コンテナなし | project `wd-<呼び名>`のコンテナが無い |
| 再作成待ち | 存在するコンテナのラベルの名義が、記録の名義と違う |

### `wd ls <呼び名>`

instanceの列挙である。`$WD_ROOT/workspaces/<呼び名>/`が無ければ「実体化されていない。先に`wd up <URL> --identity <キー>`」というエラーにする。コンテナの稼働の有無によらず、コンテナの中のwdは呼ばず、`instances/`の直下のエントリ名を1行1つで標準出力に出す。列挙の仕方はホストが読むパスの一覧と検証の節を見る。`instances`がsymlinkなら列挙せず、そのことを表示する。書式に合わない名前は「不正な名前」の1語で出す。instance.lockなど`instances/`の配下のファイルはホストは開かない。

## init

### 使い方

使い方は`wd init --root <dir>`だけである。ホスト専用で、gitもdockerも呼ばない。`<dir>`が絶対パスでなければエラーにする。`<dir>`が無ければ作り、その下に`controls/`と`workspaces/`を作る。書くのはこの3つのディレクトリと`~/.config/wd/config.yaml`と`~/.config/wd/identities.yaml`である。名義の項目は引数では受けない。発行サービスのインストールは`init`ではなくwdリポの`service/install`が行う。PEMは人が置く。rootの解決と祖先の`.git`の拒否は配置の節のrootの解決を見る。`init`は`--root`の値を同じ検査に通し、通らなければ`config.yaml`を書かない。

### config.yaml

| キー | 値 |
| --- | --- |
| `root` | 実体の領域`$WD_ROOT`のディレクトリ。絶対パス |

キーはこの1つだけである。initはsetの節の`set`の出力の書式で書き出し、読むときはworkspace.yamlの節の受け付けるYAMLの書式で読む。

### 名義台帳の雛形

`identities.yaml`である。無ければ、エントリを持たず、github-app型とgithub-user型のエントリの書式を行頭`#`のコメント行で示したファイルを書く。あれば触らない。名義の項目は引数で受けず、エントリは人が書く。プレースホルダは残さない。書式は受け付けるYAMLの書式の小節のとおりで、最上位のキーは`identities`である。エントリのキー表は名義と資格情報の節の名義台帳の小節を見る。

### 既にあるとき

`~/.config/wd/`は人が置く領域で、wdは消さない。`init`は既にあるファイルを消さず、上書きしない。

| 状態 | 動き |
| --- | --- |
| `config.yaml`が無い | `root:`を書く |
| `config.yaml`があり`root:`が同じ値 | 書かない |
| `config.yaml`があり`root:`が違う値 | 書かずに両方の値を表示してエラーにする。変えるときは人が`config.yaml`を直す |
| `identities.yaml`が無い | エントリを持たない雛形を書く |
| `identities.yaml`がある | 触らない |

## エラーの一覧

この文書の全コマンドのエラーの索引である。「エラーにする」の意味は冒頭にある。表示する文には対象を示し、対処を添える。各コマンドの詳しい規則はそのコマンドの節を見る。`up --check`は`up`と同じ場面で同じ文でエラーになる。

| コマンド | 場面 | 表示する文の要点 | 対処 |
| --- | --- | --- | --- |
| `up`・`down`・`ls`・`open`・`close`とホストの`set` | rootが決まっていない | 「rootが決まっていない」。ホストの`set`だけはエラーにせず、書く先の検査を飛ばして書く | `wd init --root <dir>` |
| `up` | `$WD_ROOT`のディレクトリが無い | 「rootが無い」 | `wd init --root <dir>` |
| `up` | `$WD_ROOT`が`..`の成分を持つ | 値と出どころと、解決したパス | `WD_ROOT`か`config.yaml`の`root:`を解決したパスにする |
| `up` | `$WD_ROOT`が0x00から0x1F、0x7F、U+0080からU+009F、U+2028、U+2029、U+FFFE、U+FFFFを含む | 値と出どころと、含む文字のコードポイント | その文字を含まないrootにする |
| `init`・`up`・`down`・`ls`・`open`・`close`とホストの`set` | rootかその祖先に`.git`がある。文字列のままでもrealpathでも | 「rootがgitの作業ツリーの中にある」と見つけたパス | `.git`を消すか、rootを別の場所にする |
| `init` | `--root <dir>`が絶対パスでない | 値を示す | 絶対パスで与える |
| `init` | `config.yaml`の`root:`が違う値 | 両方の値 | 人が`config.yaml`を直す |
| ホスト専用コマンド | コンテナの中で打った。ホストで`WD_WORKSPACE`がexportされている場合を含む | 「ホストで実行する」 | ホストで打つ。ホストなら`WD_WORKSPACE`を外す |
| `wd internal` | ホストで打った | 「コンテナの中で実行する」 | 打たない |
| `wd internal` | `WD_WORKSPACE`の値が名前の書式に合わない | 値を示す | `down`してから`up`で生成物を作り直す |
| 呼び名を受けるコマンド | 引数がURLの2つの書式にも呼び名にも合わない | 引数を示して「URLの2つの書式にも呼び名にも合わない」 | 引数を直す |
| `open`・`close`・`down`・`ls <…>` | URLを渡した | 「呼び名で指す」 | `wd ls`で呼び名を確かめる |
| `up` | `--name`か`--identity`の値が名前の書式に合わない | 値を示す | 直す |
| 記録を読む全コマンド | 記録の識別子がURLの書式に合わない。`name`・名義・リポ名が名前の書式に合わない。ラベルが欠けている | 「記録なし」 | `wd down <呼び名>`してからディレクトリを手で消し、`wd up <URL>`で作り直す |
| 記録を読む全コマンド | `.devcontainer/`が実ディレクトリでない、symlink、配下にsymlinkか、通常ファイルでも実ディレクトリでもないものがある | 読まず書かずにエラーにする。パスを表示する | 中を確かめ、`wd down <呼び名>`してからディレクトリを手で消し、`wd up <URL>`で作り直す |
| `up <URL>` | 走査で、読めないディレクトリか、記録が無いか検査を通らないディレクトリがある | その名前を表示する | `wd down <名前>`してからディレクトリを手で消し、`wd up <URL>`で作り直す |
| `up <URL>` | 走査で、書式に合わない名前のディレクトリがある | その名前を表示する | 手で消す |
| `up <URL>` | 実体化済みで、`--name`に別の名前を付けた | 「`<呼び名>`として実体化済み」 | `--name`を外す |
| `up <URL>` | 未実体化で`--identity`が無い | 「`--identity`が要る」 | `--identity <キー>`を付ける |
| `up` | 名義台帳にそのキーが無い | キーを示す | `--identity`で名義台帳にあるキーを選ぶか、`~/.config/wd/identities.yaml`にエントリを足す |
| `up` | 名義台帳が受け付けるYAMLの書式に合わない | 行番号と列番号と理由を示す | 台帳を直す |
| `up` | 前提検査。devcontainer CLIかdockerが無い | 無いものを示す | インストールする |
| `up` | 前提検査。gitが無いか、バージョンが2.32より古い | gitのバージョン | gitを2.32以上にする |
| `up` | 前提検査。発行ソケットへの試し発行が失敗 | ソケットのパスと失敗の内容 | `service/install`と発行サービスの起動、PEMの権限、時計のずれを確かめる |
| `up` | 前提検査。Lingerが無い | 「Lingerが無い」 | `loginctl enable-linger` |
| `up` | 前提検査。wdのReleaseかfeatureのバージョンが未公開、または届かない | タグか参照を示す | 公開されたバージョンのwdに入れ替えるか、pre-releaseを出す。届かないときは到達を確かめる |
| `up` | 前提検査は全件を集めてから報告する | 欠けたものの一覧 | 上の各行 |
| `up` | 手順7。project `wd-<呼び名>`のコンテナのラベルが別の場所を指す | 「別の場所のworkspaceが同名で存在する」とそのworking_dir | 最初の実体化なら`--name`で別の呼び名。実体化済みなら、別の場所のコンテナの中の作業を確かめてから`docker rm -f -v`で消し、ネットワーク`wd-<呼び名>_default`の`wd.workdir`が自分のrootのものでなければ、接続が無くなってから`docker network rm`で消し、`up`を打ち直す。wdの`down`は、別の場所のコンテナもネットワークも消さない |
| `up <URL>` | controlのコピーを作る位置がsymlink | パスを表示する | 手で確かめて消す |
| `up` | fetchが失敗 | URLを示して「controlに届かない」 | 到達と資格情報を確かめる。github-app型はGitHub Appの対象にcontrolがあること |
| `up` | fetchの後にoriginのrefが1本も無い | 「originが空」 | 自分のcloneで`wd set`し、commit・push |
| `up` | refはあるが`origin/HEAD`が決まらない。または`origin/HEAD`の先頭にworkspace.yamlが無い | 別ブランチにあればブランチ名を表示して「PRをマージする」。無ければ「自分のcloneで`wd set`し、commit・push」。実体化済みの呼び名なら「同期」の節の閉じ方も案内 | 左のとおり |
| `up` | validateを通らない | 欠けたキーと不正な値の一覧。modeが100644でなければ「workspace.yamlが通常ファイルでない」とmode | 自分のcloneで直して、commit・push |
| `up` | 手順3。`origin/HEAD`の先頭に`.devcontainer/devcontainer.json`が無い。`.devcontainer`がディレクトリでない | 「`origin/HEAD`に`.devcontainer/devcontainer.json`が無い」。ディレクトリでなければ「`.devcontainer`がディレクトリでない」とmode | controlの既定ブランチに、PRで`.devcontainer/devcontainer.json`を足す |
| `up` | 手順3。`.devcontainer/`の下にsymlink、submodule、`100644`と`100755`以外のmodeのエントリがある | パスとmode | 通常ファイルにするか、消す |
| `up` | 手順3。`.devcontainer/`の下のパス名が規則に合わない。ファイルの個数か、内容の合計か、devcontainer.jsonの1 MiBが上限を超える | パスか、超えた上限と値 | 名前を直すか、減らす |
| `up` | 手順3。`.devcontainer/`の直下の最初の成分が`compose.yaml`のパスか、`devcontainer-lock.json`の下のパスがある | 「wdが書くファイルと重なる」とパス | 消すか、名前を変える |
| `up` | 手順4。controlのdevcontainer.jsonがJSONCとして読めない。UTF-8でない、構文の誤り、重複キー、最上位がオブジェクトでない、入れ子が16段を超える | 行番号と列番号と理由 | 直す |
| `up` | 手順4。devcontainer.jsonの型が合わない。`image`・`remoteUser`が文字列でない、`features`・`containerEnv`・`remoteEnv`がオブジェクトでない | 行番号と列番号とキーと型 | 直す |
| `up` | 手順4。devcontainer.jsonに`image`と`build`の両方がある、またはどちらも無い | 行番号と列番号と「`image`か`build`のどちらか1つが要る」 | 直す |
| `up` | 手順4。devcontainer.jsonの`build`の中身が合わない。`dockerfile`が無い、`dockerfile`・`context`・`args`・`target`以外のキーがある、型が合わない、`dockerfile`が`/`で始まるか`.devcontainer/`の外を指す、`context`が`.`でない、`args`のキーが`^[A-Za-z_][A-Za-z0-9_]*$`に合わない。最上位に`dockerFile`か`context`がある | 行番号と列番号とキーと理由 | `.devcontainer/`の中のDockerfileを`build`で指す |
| `up` | 手順4。`image`か`build`の中の文字列が、0x00から0x1F、0x7F、U+0080からU+009F、U+2028、U+2029、U+FFFE、U+FFFFを含む | 行番号と列番号とキーと、含む文字のコードポイント | 消す |
| `up` | 手順4。devcontainer.jsonに`dockerComposeFile`がある | 行番号と列番号と「compose形式の構成は受け付けない」 | `image`か`build`で書く |
| `up` | 手順4。devcontainer.jsonに`service`、`runServices`、`workspaceFolder`、`workspaceMount`のどれかがある | 行番号と列番号とキー名 | 消す |
| `up` | 手順4。devcontainer.jsonの`features`にwdのfeatureかエージェントのfeatureがある。バージョンは問わない | 行番号と列番号と参照 | 消す。wdが足す |
| `up` | 手順4。`containerEnv`か`remoteEnv`の名前が、`WD_`で始まるか、wdが書く環境変数か`PATH`と重なる | 行番号と列番号と名前 | 名前を変える。`PATH`はDockerfileの`ENV`で足す |
| `up` | 手順4。devcontainer.jsonに、`${localEnv:`で始まる参照、`${env:`で始まる参照、`${localWorkspaceFolder}`、`${localWorkspaceFolderBasename}`か、その`:`で始まる既定値の付いた書き方がある | 行番号と列番号と見つけた参照 | 消す。生成物はホストによらず同じにする |
| `up` | `control:`が指すrepos[]のurlの識別子がcontrolのコピーの識別子と違う | 両方の識別子 | workspace.yamlの`control:`か、指したURLを直す |
| `up` | workspace.yamlの`name`が記録の`name`と違う | 両方の値 | 元の`name`に戻すPRをマージする。または「同期」の節の閉じ方で消してから`wd up <URL> --identity <キー>`で作り直す |
| `up <URL>` | 呼び名が別のURLのworkspaceで使用済み | 呼び名と相手の識別子 | `--name <別の呼び名>` |
| `up <呼び名>` | ディレクトリが無い | 「実体化されていない。先に`wd up <URL> --identity <キー>`」 | `wd up <URL> --identity <キー>` |
| `up <呼び名>` | 記録の識別子が指すcontrolのコピーが無い | 「controlのコピーが無い。URLで指し直す」 | `wd up <URL>` |
| `up <呼び名>` | `--name`を付けた | 「`--name`はURLで指すときだけ」 | 外す |
| `up` | `--identity`が記録と違い、コンテナの`wd.identity`のラベルが新しい名義と違う | 記録を書き換えたうえで「再作成が要る。`down`してから`up`」 | `wd down <呼び名>`、`wd up <呼び名>` |
| `up` | 稼働中のコンテナが生成物と一致せず、dirtyか未pushがある | 「退避されていない作業がある」とリポとinstance。`down`は案内しない | `wd open`か`devcontainer exec`で入り、退避する |
| `up` | 稼働中のコンテナが生成物と一致せず、dirtyも未pushも無い | 「再作成が要る。`down`してから`up`」 | `wd down <呼び名>`、`wd up <呼び名>` |
| `up` | 停止中のコンテナが生成物と一致しない | 「生成物と一致しない停止コンテナがある。`down`してから`up`」 | 同上 |
| `up`・`down` | `wd internal check`が終了1か、書式に合わない行を返した | 「先にコンテナ内で退避を確かめてから`down --force`」 | `wd open`か`devcontainer exec`で入り、確かめる |
| `up` | `wd internal up`か`wd internal check`がコンテナの中から発行ソケットに接続できない | 「発行ソケットが無効になっている。`down`してから`up`」 | `wd down <呼び名>`、`wd up <呼び名>` |
| `up` | `wd internal up`で、渡したSHAがcontrolのbareに無い | 「originとホストのcontrolのコピーが一致していない。ホストで`wd up`をやり直す」 | `wd up <呼び名>` |
| `up` | `wd internal up`で、controlのbareか、repos[]のリポのbareの`remote.origin.url`が無いか、その識別子が渡したURLかrepos[]の`url`と違い、そのbareにinstanceのworktreeがある | リポ名と両方の識別子 | コンテナの中でそのbareのworktreeの作業を退避し、bareを消してから`wd up <呼び名>`。やり直すだけでは同じところでエラーになる |
| `up` | `wd internal up`で、`git`か`gh`か`tmux`が無い | 無いツールを全部挙げて「imageに要るツールが無い」 | controlのDockerfileかimageに入れ、`wd down <呼び名>`、`wd up <呼び名>` |
| `up` | `wd internal up`で、コンテナの`git`が2.36より古い | 見つけたバージョンと「コンテナのgitが古い」 | controlのDockerfileかimageのgitを2.36以上にし、`wd down <呼び名>`、`wd up <呼び名>` |
| `up` | `wd internal up`でコンテナの中のfetchが失敗 | リポ名と「originに届かない」 | 到達と資格情報を確かめる |
| `up` | `wd internal up`で、除去するbareかworktreeにdirtyか未pushがある | リポ名とinstance名 | 退避してからやり直す |
| `up --check` | 未実体化のURLで、上の場面でエラーになるか、全部通った | `up`と同じ文。自分が作ったcontrolのコピーを消して終わる | 左のとおり |
| `open` | 呼び名が実体化されていない | 「実体化されていない。先に`wd up <URL> --identity <キー>`」 | `wd up <URL> --identity <キー>` |
| `open` | コンテナが動いていない | 「稼働中のコンテナが無い。先に`wd up <呼び名>`」 | `wd up <呼び名>` |
| `open` | Claudeにログインしていない。`devcontainer exec`で呼んだ`claude auth status`が0以外 | 「Claudeにログインしていない」とログインのコマンド行 | 表示された`devcontainer exec … -- claude auth login`を打つ |
| `open` | `claude auth status`をコンテナの中で実行できない。`devcontainer exec`が失敗した、`claude`が無い | 「Claudeのログインを確かめられない」と出力の末尾 | imageとagentのfeatureを確かめ、`wd down <呼び名>`、`wd up <呼び名>` |
| `open` | `.wd/workspace.yaml`が無い | 「`wd up`が終わっていない。ホストで`wd up`」 | `wd up <呼び名>` |
| `open` | 引数が名前1つ、Issue1つ、PR1つ、別々のリポのPR複数、のどれでもない | 引数を示す | openの節の引数の書式にする |
| `open` | コンテナが返した種別が`issue`でも`pr`でもない。題名を読めない | 引数を示す | リポと番号とbotの権限を確かめる |
| `open` | 同じ名前のinstanceを違う`refs`で開き直した | 名前と両方の`refs` | `close`してから`open` |
| `open` | 残っていたローカルの`wt/<instance名>`が基点に無いcommitを持つ | リポ名とブランチ名 | コンテナの中でpushするか整理する |
| `open` | コンテナの中のfetchがoriginに届かない | リポ名とURL | 到達を確かめる |
| `open` | claudeのログイン後の初回画面を進められない | 画面の末尾と接続のコマンド行 | セッションに入って進める |
| `open` | claudeの、フォルダを信頼するかの確認に答えられない | 手動承認を案内 | セッションに入って承認する |
| `open` | claudeが起動してすぐ終わった。`--continue`を外して起動し直しても終わった | 「claudeが起動してすぐ終わった」と画面の末尾 | コンテナの中で`claude`を起動して原因を確かめる |
| `close` | コンテナが無いか停止中。`--force`でも同じ | 「稼働中のコンテナが無い。`wd up`で起動してから」 | `wd up <呼び名>` |
| `close` | dirtyか未pushがある | リポ名 | 退避する。退避の方法は未決。shokkunrf/autopilot-sandbox#49で決める |
| `down` | `$WD_ROOT/workspaces/<呼び名>/`が無い | 「実体化されていない。先に`wd up <URL> --identity <キー>`」 | `wd ls`で呼び名を確かめる |
| `down` | 記録が無いか検査を通らない | 「記録なし」と表示して進む。エラーにしない | コンテナとネットワークを消した後、ディレクトリを手で消し、`wd up <URL>`で作り直す |
| `down` | 生成物と一致せず、`wd internal check`でdirtyか未push | 「退避されていない作業がある」 | 退避するか、`--force` |
| `down` | ネットワーク`wd-<呼び名>_default`の`wd.workdir`が自分のrootと一致し、`wd.control`か`wd.name`が記録と一致しない。`--force`でも同じ | 「記録と一致しないネットワーク」と両方の値 | ネットワークに接続中のコンテナが無いことを確かめ、`docker network rm`で人が消してから`up` |
| `down` | ネットワーク`wd-<呼び名>_default`に接続中のコンテナがある。`--force`でも同じ | 接続中のコンテナの名前 | そのコンテナを止めて消してからやり直す |
| `ls <呼び名>` | 呼び名が実体化されていない | 「実体化されていない。先に`wd up <URL> --identity <キー>`」 | `wd ls`で呼び名を確かめる |
| `ls <呼び名>` | `instances`がsymlink | 列挙せずそのことを表示する | コンテナの中で確かめる |
| `set` | ホストで、書く先が文字列のままかrealpathで`$WD_ROOT`の配下 | 「コンテナ内で打つ」 | instanceの中で打つ |
| `set` | 書く先かその親がsymlink | 書かずにパスを表示する | 実ディレクトリで打つ |
| `set` | 結果がvalidateを通らない | 欠けたキーと不正な値。書かない | 足りないキーを与える |
| `set` | コンテナの中で、cwdがinstanceの外 | 「instanceの中で打つ」 | instanceの中で打つ |
| `validate` | キー表に無いキーがある。`identity:`、`features:`、`image:`を含む | キーを示す | 消す |
| `validate` | 受け付けるYAMLの書式に合わない。UTF-8として読めない、YAMLとして読めない、2つ目の文書、anchor、alias、core schemaに無いtag、重複キー、上限を超える、型の不一致 | 行番号と列番号と理由を示す。文字列を取るキーに引用符の無い`true`や数があれば、引用符で囲むよう促す | 直す |
| `validate` | 値が書式に合わない。`name`、`url`、`default_ref`、`agent` | 値を示す。`url`のhostが`github.com`でなければそのhostを示す。`agent`は許す語を添える | 直す |
| `validate` | `control:`が指す`name`がrepos[]に無い | `control:`の値と存在する`name` | 直す |
| `validate` | repos[]の`name`が重複。URLの識別子が重複 | 重なる値 | 直す |
| `validate` | repos[]が空 | 「repos[]が空」 | controlを足す |

## 終了コードと出力

### 終了コード

| 終了コード | 意味 |
| --- | --- |
| 0 | 通った |
| 1 | エラーになった。前提の欠落でも実行の失敗でも1 |

前提の欠落と実行の失敗は終了コードで区別しない。呼ぶ側は標準エラーの文で区別する。`wd internal`の終了コードも0と1で、ただし`wd internal gh`は本来の`gh`の終了コードをそのまま返す。ホストは終了1と書式に合わない行を、dirtyと未pushが不明として扱う。

`up --check`は、`up`ならエラーになる状態で1、進める状態で0を返す。生成物の違いの有無は標準エラーに表示し、書かない。違いがあっても`up`が進める状態なら0である。

エラーにせず表示する場面もある。`up`がworkspaceのディレクトリ直下の想定外のエントリを名前で表示するとき、`down`がdirtyと未pushの一覧や「コンテナなし」や「記録なし」を表示するとき、`ls`が「記録なし」や「不正な名前」の行を出すときは、表示したうえで続け、0で終わる。

### 出力先

| 出力先 | 何を出すか |
| --- | --- |
| 標準エラー | 表示する文すべて。エラーの文、前提検査の報告、続行しながら表示する名前、`up --check`の報告 |
| 標準出力 | データだけ |

標準出力に出すデータは次のとおりである。それ以外のコマンドは標準出力に何も出さない。

| コマンド | 標準出力 |
| --- | --- |
| `ls` | 1行1workspaceの一覧 |
| `ls <呼び名>` | instanceの一覧 |
| `set` | 作成か更新かと、書いたパス |
| `open` | 接続URLだけ。接続のコマンド行は標準エラー |
| `wd --version` | バージョン |

前提検査の報告は、全件を集めてから1件1行で出す。各行には対象を示す。

### コンテナ由来の文字列

`wd internal`の出力とIssueやPRの題名など、コンテナから受け取った文字列は、ホストの文と混ざらないように出す。各行の先頭に接頭辞`> `を付けた引用ブロックにし、20行まで、1行200文字までを出す。超えた分は「以下省略」と添える。ツールのログのように末尾が要るものは、最後の20行を出し、それより前を省いたと添える。制御文字と改行は除く。ホストの案内文にコンテナ由来の文字列を埋め込まない。`open`が出す接続URLは、`https://claude.ai/code/[A-Za-z0-9_-]+`に一致するものだけをURLとして出す。

## 同期

### 方向

同期はworkspace.yamlと`.devcontainer/`から実体への一方向だけである。`up`が毎回、controlのコピーをfetchした直後のoriginの既定ブランチの先頭にあるworkspace.yamlと`.devcontainer/`と、ホストの実体を突き合わせて差分を埋める。逆方向は無い。実体を手で変えてもworkspace.yamlには戻らず、次の`up`が不一致として表示する。

マージしただけでは反映されない。各ホストで`wd up <呼び名>`を打ったときに反映される。`open`は`up`を呼ばず、controlへfetchもしない。常駐の監視も、マージ直後の自動の実行も無い。続けて開くときは`wd up <呼び名> && wd open <呼び名> <instance名>`と打つ。

### 変更の流れ

| 順 | 誰が | 何を |
| --- | --- | --- |
| 1 | agentか人 | instanceのcontrolのworktreeで`wd set`する |
| 2 | 人かスキル | commitしてPRを出す |
| 3 | 人 | マージする。ここがゲートである |
| 4 | 人 | 各ホストで`wd up <呼び名>`を打つ |

controlの`.devcontainer/`の変更も、同じ流れで承認を受ける。上の表の順1では`wd set`の代わりに、controlのworktreeでファイルを編集する。repos[]の増減と`agent`の変更と、`.devcontainer/`の変更は生成物を変えるので、`up`は「再作成が要る」というエラーにする。`down`してから`up`で、コンテナの作り直しと、bareとworktreeの取得と除去を行う。セッションは終わる。

`up`を打つ場面は、workspace.yamlか`.devcontainer/`を変えた後、ホストを再起動した後、ホストのwdのバージョンを上げた後である。発行ソケットのunitを再起動した後は`down`してから`up`である。新しいworkspaceの流れと別のマシンでの実体化はrunbookにある。

### rootは1つ

1つのホストで使うrootは1つで、`config.yaml`の`root:`である。複数のrootを使い分ける運用はしない。1つのrootの中で、同じURLは1つしか実体化しない。同じcontrolを別の名義で動かすときは、`wd up <呼び名> --identity <別のキー>`で名義を変えて作り直す。upの手順の節の名義の選び直しを見る。wd自身の開発で新しい版を試すときも、別のrootではなく試し用のcontrolリポを使う。バージョンの対応と未公開の検出の節のpre-releaseでの開発の反復を見る。

compose project名`wd-<呼び名>`はホスト全体で1つなので、以前のwdなどが作った別の場所のコンテナと名前がぶつかりうる。扱いは、生成物の記録項目の節の自分のrootの照合と、エラーの一覧の節の`up`の手順7の行を見る。

### controlのworkspace.yamlを消した後の閉じ方

未決。shokkunrf/autopilot-sandbox#66で決める。決まるまでの暫定の手順は次のとおり。

| 状態 | 手順 |
| --- | --- |
| コンテナが稼働中 | `down`より先に`wd close <呼び名> <instance名>`を各instanceに打ち、次に`wd down <呼び名>`を打つ。どちらも`--force`を付けない。dirtyと未pushの検査が行われる。最後にディレクトリを手で消す。workspaceをホストから消すの節を見る |
| コンテナを消した後 | `up`で起動できない。ディレクトリを手で消す。未pushの作業の検査は行われない |

実体化の後にworkspace.yamlの`name`が変わったworkspaceを作り直すときも同じ手順で消し、`wd up <URL> --identity <キー>`で作り直す。

### 試し用のcontrolリポ

マージの前のworkspace.yamlと`.devcontainer/`ではコンテナを起動できず、できるのは`wd validate`までである。imageが取得できるかとコンテナが立つかを確かめるときは試し用のcontrolリポを使う。手順と後始末はrunbookの試し用のcontrolリポの節にある。wdに足すものは無い。

## 未決の項目

この文書が空けている点である。案は書かない。

| 点 | 決める場所 | この文書で空いている箇所 |
| --- | --- | --- |
| 発行サービスのサブコマンドの名前 | #24 | 発行サービスのファイルの段落。unitが起動するサブコマンド |
| トークンを取得するコマンドの仕様と名前 | #31 | ADR-0020が挙げる3つ目の補助。この文書ではcredential helperと`gh`のshimが発行ソケットから直接トークンを得る |
| controlのdevcontainer.jsonから通すキーの許可 | shokkunrf/autopilot-sandbox#128。shokkunrf/autopilot-sandbox#62と合わせる | 「生成物」の節の、controlのdevcontainer.jsonの検査の表の下にある、上に無いキーの一覧。controlのfeatureのメタデータが宣言する`mounts`、`privileged`、`capAdd`、`entrypoint`も含む。決まるまで、wdは通すキーを検査しない |
| closeの退避 | shokkunrf/autopilot-sandbox#49 | `close`が何をどこへ退避し、どのブランチにcommitするか |
| controlのworkspace.yamlを消した後の閉じ方 | shokkunrf/autopilot-sandbox#66 | 「同期」の節の暫定の手順 |
| github-user型のトークンの出どころ | #26 | 「名義と資格情報」の節の発行サービスが返すもの |
| workspace.yamlのキー表の確定 | shokkunrf/autopilot-sandbox#47 | 「workspace.yaml」の節のキー表。決まるまでキーは`name`・`control`・`agent`・`repos`の4つ |
| コンテナのrootのuidの扱い | shokkunrf/autopilot-sandbox#64 | 「配置」の節の所有の規則と「featureとバージョン」の節の`install.sh --container`が行うことと「workspaceをホストから消す」の節 |
| owner違いのリポへのトークンの限定 | shokkunrf/autopilot-sandbox#26 | 「名義と資格情報」の節の発行サービスが返すもの |
| CIへのwdのインストールの経路 | shokkunrf/autopilot-sandbox#63 | 「validate」の節のCI |
| 名義台帳の置き場を環境変数で上書きする手段 | #14 | 「名義と資格情報」の節の名義台帳 |
