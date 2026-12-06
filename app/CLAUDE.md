# app/CLAUDE.md

wdの実行ファイルのcrate。cargoはこのディレクトリで実行する。`rust-toolchain.toml`はカレントディレクトリから探されるためである。

## コマンド

```sh
cargo fmt --check                                                  # 整形
cargo clippy --locked --all-targets -- -D warnings                 # lint
cargo test --locked                                                # テスト
cargo test --locked --target x86_64-unknown-linux-musl             # muslでのテスト
cargo deny --locked check -D warnings                              # 依存の許可リスト、advisory、ライセンス、取得元
cargo build --locked --release --target x86_64-unknown-linux-musl  # リリースと同じ静的リンクのビルド
```

CIは`RUSTFLAGS=-D warnings`で走る。`wd --version`が出すバージョンは、`Cargo.toml`の`version`である。静的リンクになったかは、`readelf -lW target/x86_64-unknown-linux-musl/release/wd`にINTERPが無く、`readelf -dW`にNEEDEDが無いことで確かめる。

## バージョンを揃える場所

上げるときは、同じ行の場所をすべて揃える。

| もの | 場所 |
| --- | --- |
| Rust | `rust-toolchain.toml`、`../.devcontainer/devcontainer.json`、shokkunrf/autopilot-sandboxの`workspaces/autopilot/.devcontainer/Dockerfile` |
| cargo-deny | `../.devcontainer/Dockerfile`、`../.github/workflows/ci.yml`、shokkunrf/autopilot-sandboxの`workspaces/autopilot/.devcontainer/Dockerfile` |
| cargo-about | `../.github/workflows/release.yml` |
| musl（Rustに同梱） | `../.github/workflows/ci.yml`の`static`の`MUSL_VERSION`と、`../.github/workflows/release.yml`の`MUSL_VERSION`と`MUSL_SHA256`。Rustを上げて同梱のmuslのバージョンが変わると、`static`が止まる |

## 実装規約

- エラーは自前のenumと手で書いた`Display`で表す。thiserrorとanyhowは使わない
- 標準出力のパイプの読み取り側が先に閉じたとき（`BrokenPipe`）は、エラーを出さずに0で終わる。`wd … | head`のような使い方と、`pipefail`のscriptを失敗させないため
- unwrap、expect、`panic!`、`todo!`、`unreachable!`、`let _ =`でResultを捨てることを禁じる。テストのコードでは許す。`print!`、`println!`、`eprint!`、`eprintln!`は書き込みに失敗するとpanicし、終了コードが0と1から外れるので、clippyの`print_stdout`と`print_stderr`で禁じ、出力は書き込みのエラーを扱う形で行う
- 警告をエラーにするのはCIの指定だけで、Cargo.tomlには書かない。clippyは既定のlintグループに個別のlintを足し、pedanticは入れない
- 検証済みの値は中身をprivateにした型にし、値を作る関数は検証の関数だけにする。コンテナ由来の文字列は受け取った時点で未検証の型に包み、中身を取り出すメソッドを検証と表示用のエスケープだけにする。未検証の型はジェネリクスにしない
- crateは1つ。発行サービスは秘密鍵を扱うので`issuer`モジュールに分け、コマンドのモジュールとは互いに参照しない。コマンドは`src/commands/`にサブコマンドごとのモジュールとして置き、ホストとコンテナのどちらで動いてよいかは各コマンドの定義に持たせ、dispatchで検査する
- モジュールの置き場は使い手で決め、使い手は今のコードだけでなく、仕様が定める先のコマンドも含めて数える。1つのコマンドだけが使うモジュールは、そのコマンドの下の`src/commands/<コマンド>/`に置く。複数のコマンド、`issuer`、他の共有モジュールが使うモジュールと、`fs`と`process`のラッパーは、`src/`直下に`error`や`output`のように機能の名前で平らに置く。同じ領域のモジュールが増えたときだけ、その領域の名前のディレクトリにまとめる。`common`や`util`のような寄せ集めのモジュールは作らない。`mod.rs`は使わず、`commands.rs`と`commands/`のように置く
- 外部コマンドの呼び出しとファイルシステムへの操作はそれぞれ1か所のラッパーに集め、それ以外での直接の呼び出しを`disallowed-methods`で禁じる。開くことに限らず、`metadata`、`read_dir`、`remove_dir_all`、`canonicalize`のようにsymlinkを辿る操作も対象にする
- 発行サービスの秘密鍵を使う処理は、処理の時間が鍵に依らない実装で行い、タイミング攻撃について未修正のadvisoryがある実装は使わない。コンテナは要求を繰り返して応答の時間を測れるからである。暗号はringを使う。rsaはタイミング攻撃のadvisoryが未修正、aws-lc-rsは起動の最初に走るCの初期化を持つので使わない。JWTは自前で組む。HTTPSはureq v3とrustlsで、暗号の実装はring。ルート証明書はwebpki-rootsを埋め込み、その更新をリリースのきっかけにする
- 生成物の変更検知のハッシュは、ringを足すtaskが`ring::digest`に置き換えるまで、リポ内のSHA-256で計算する
- 他のcrateはlexopt、serde、serde_json、libc、base64。libcは`O_NOFOLLOW`のような定数だけに使う。時刻の書式は自前で書き、ログのcrateは使わない。YAMLはsaphyr-parserのeventを読み、構造体へ手で移す。serde-saphyrは使わない。`deserialize`のfeatureが入れるencoding_rsが、x86_64でインラインアセンブリ（`asm!`）をコンパイルするからである。saphyr-parserの依存のthiserrorは入るが、wdのエラーには使わない
- Cやアセンブリを含む依存はringだけ。build scriptを持つcrateは個別に許可する。ctor、linkme、inventoryを禁じる
- 単体テストは同じファイルの`mod tests`。結合テストは`tests/`で実際のgitを使う。dockerが要るテストは`#[ignore]`にしてCIの別のジョブで走らせる。dev-dependenciesも許可リストの対象
- muslのビルドはmusl-toolsと`--target x86_64-unknown-linux-musl`で行う
- 自前のマクロ、async、実装が1つの自前のtraitとジェネリクス、参照を持つ構造体を禁じる
- 使う側がまだ無いコードは足さない。`expect(dead_code)`が要るものは、使う側と同じtaskで足す
- レビューを行ったかは自動で検査せず、文で定める

## CIで検査する規約

| 規約 | 場所 |
| --- | --- |
| unsafeの禁止 | `Cargo.toml`の`[lints.rust]`の`unsafe_code = "forbid"` |
| unwrapなどとprint系の禁止 | `Cargo.toml`の`[lints.clippy]`。`dbg!`と`.ok()`でResultを捨てることも禁じる。テストのunwrap、expect、`panic!`は`clippy.toml`の`allow-*-in-tests`で許す。それ以外をテストで使うときと、結合テストの`#[test]`の外の補助関数では、その場所に`allow`を付ける |
| `mod.rs`の禁止 | `Cargo.toml`の`[lints.clippy]`の`mod_module_files` |
| 外部コマンドとファイルシステムのラッパー | `clippy.toml`の`disallowed-methods`。ラッパーの関数にだけ`#[allow(clippy::disallowed_methods)]`を付ける。結合テストは実行ファイルと実際のgitを子プロセスとして実行するので、ファイル全体で許す |
| 依存の許可リスト、build script、禁じるcrate、advisory、ライセンス | `deny.toml`。crateの追加と更新は`bans.allow`のバージョンの変更を伴い、人が承認する |
| コンパイラのバージョン | `rust-toolchain.toml` |
| 静的リンク | `../.github/workflows/ci.yml`の`static`と`../.github/workflows/release.yml`の、readelfの検査 |

CIで検査しないものは、レビューで見る。

- `_ = expr;`でResultを捨てること。捕まえるlintが無い
- コマンドと`issuer`が互いに参照しないこと
- 各コマンドが動いてよい場所の検査
- 検証済みの型
- 自前のマクロ、async、参照を持つ構造体の禁止
- `deny.toml`の`licenses.allow`と`about.toml`の`accepted`が揃っていること。ずれると、リリースで止まる

標準エラーへの書き込みの失敗は報告する手段が無いので、`output::report`だけが文に`#[allow(clippy::let_underscore_must_use)]`を付けて捨てる。

## ファイル構成

- `src/main.rs` — 引数の解析とコマンドのdispatch
- `src/commands.rs` — サブコマンドのモジュールの宣言。各コマンドは`src/commands/`に置く
- `src/commands/down.rs` — `down <呼び名> [--force]`。第1引数が呼び名であること（URLは「呼び名で指す」で止める）を確かめ、workspaceのディレクトリが無ければ止まり、記録が無いか検査を通らなければ「記録なし」と言って進む。自分のrootのコンテナを停止中も含めて対象にし、別の場所のコンテナはIDと作業ディレクトリを見せるだけで触らない。ラベルが記録にならないコンテナは、`--force`が無ければ止まり、あれば対象に入れる。停止していない（`paused`と`restarting`も含む）対象があれば、dirtyと未pushは不明だと`--force`でも言う。記録があり、停止していない対象の記録のハッシュが記録と違えば、外すリポが分からないので、`--force`が無ければ消す前に止まる。対象が無ければ「コンテナなし」と言う。その後、ネットワークを消す
- `src/commands/down/network.rs` — 手順5。`docker network ls --no-trunc`で名前が`wd-<呼び名>_default`のネットワークを全部挙げ（名前は取得後にも照合する）、`docker network inspect`で、IDと名前（挙げたものと同じことを確かめる）と`wd.workdir`と`wd.control`と`wd.name`と接続中のコンテナの名前を読む。`wd.workdir`が自分のrootのものでないネットワークは、IDと`wd.workdir`を見せて残し、止まらない。自分のrootのもので、記録があり、`wd.control`か`wd.name`が記録と違うものが1つでもあれば、1つも消さずに、両方の値を見せて止まり、接続中のコンテナがあればその名前を見せて止まる。どちらも`--force`で変わらない。通れば自分のrootのものを`docker network rm`でIDを名指しして消す。ネットワークが無ければ何もしない
- `src/commands/down/remove.rs` — 対象のコンテナを、IDで`docker stop`し、`docker rm -v`で消す。IDは64桁の小文字の16進数の完全なIDだけを受け（dockerは名前をIDの前方一致より先に引くため）、最初の`stop`の前に全部を確かめ、composeのprojectでは消さない。失敗した呼び出しで止まり、それより前に消えたものはそのままにする
- `src/commands/init.rs` — `init`サブコマンド。名義台帳の雛形を持つ
- `src/commands/open.rs` — `open <呼び名> <instance名>`。第1引数が呼び名であること（URLは「呼び名で指す」で止める）と、第2引数が正準形の名前1つであること（`<リポ名>#<N>`は今は止める）を確かめてから、workspaceの実体化、記録、自分のrootの稼働中のコンテナ（状態と作業ディレクトリのラベルだけを見て、記録のラベルは見ない）、`claude auth status`を順に確かめ（失敗なら出力の最後を見せ、execそのものが動かなかった出力はログインしていないこととは分けて言う）、`exec`でコンテナの`internal open <instance名> <instance名>`を呼ぶ。コンテナを起こすことはしない。`internal open`が終了1なら、標準エラーの最後の20行と標準出力を引用ブロックで見せて止まる。成功なら`open/session.rs`でセッションを起こす
- `src/commands/open/session.rs` — instanceのtmuxのセッション`wd-<instance>`。手順ごとに`exec`で`tmux`を1回呼ぶ。`has-session`で動いていれば「既に起動済み」と接続のコマンド行を標準エラーに出して終わる。無ければ`/workspaces/<記録のname>/instances/<instance>`で`claude --remote-control --name <name>/<instance>`を`new-session -d -x 250 -y 50`で起こし（広い画面にして、instanceのディレクトリとURLが折り返されないようにする）、1秒おきに30回まで`capture-pane`で画面を見る。画面が消えて`has-session`も失敗なら止まり、フォルダ信頼のダイアログと初回画面には`send-keys`で、1回の確認につきキー1つだけで答える。接続した画面で終わるが、URLが無ければ5回までさらに見て待つ。待ちが尽きても接続していなければ、画面の末尾と接続のコマンド行を見せて止まる。tmuxの呼び出しが失敗したときは、`new-session`なら「tmuxがimageにあり動くことを確かめて`wd open`をやり直す」、他ならセッションに入るコマンド行と終えるコマンド行（`tmux kill-session`）を添える。画面は行の折り返しをつなぐ`capture-pane -J`で読む。接続URLだけを標準出力に出し、接続のコマンド行を標準エラーに出す。debugビルドだけが、テストのために`WD_TEST_POLL_MS`で待つ時間を替えられる
- `src/commands/open/screen.rs` — claudeの画面の読み取り。`https://claude.ai/code/`に続くIDの文字だけをURLとして取り出し、フォルダ信頼のダイアログは、「Accessing workspace:」の次の行から続く行をつないだものがinstanceのディレクトリ（`/workspaces/<name>/instances/<instance>`）そのものであり（claudeが画面の幅で折り返しても読める）、その次の空でない行が「Quick safety check」で始まり（claude自身の段落なので、より長いパスがディレクトリに見えることはない。claudeがこの段落の文を変えると、承認されず`TrustNotApproved`で止まる）、「Yes, I trust this folder」の選択肢があるときだけ読む。選択肢は枠線と`❯`と`<n>. `の番号があってもよく、「Yes, I trust this folder」の行と同じ桁から文が始まる続きの行を選択肢の塊とし、塊の中の`❯`が1つだけで、その行が「Yes, I trust this folder」そのものであるときだけ承認の対象にし、塊の他の行にあるときだけ`Down`の対象にする。ディレクトリが違うか無いダイアログには何も送らない。既定のまま進める初回画面を、claudeの画面に合わせた1つの定数の文字列で見分け、答えていない画面だけを返すので、答えた画面が残っていても次の画面を見落とさない。知らない画面には答えない。画面にはコンテナが出す文字も混ざるので、一致で取り出すものだけを使う
- `src/commands/up.rs` — `up`サブコマンド
- `src/commands/up/materialize.rs` — 生成物の書き込み。workspaceのディレクトリの検査、違うファイルだけの書き込み、計算した生成物に無いファイルと空のディレクトリの削除。生成物の置き場の`devcontainer-lock.json`は読まず比べず、自分のrootのコンテナが1つも無いときだけ、controlのlockの内容とgitのmode（0644か0755）で書き直すか、controlに無ければ消し、コンテナがあるときは触らない
- `src/commands/up/containers.rs` — 手順7と10。自分のrootのコンテナを選び、別の場所のものがあれば止める。通ったコンテナが、生成物のハッシュと名義に合うかを判定する
- `src/commands/up/start.rs` — 手順11。`devcontainer up`を、ホストが書いた`.devcontainer/`を作業ディレクトリにして、明示のパスで実行する。実行前にホストの1行を出し、成功では何も見せない。失敗のときだけ、標準エラーの最後の20行と、標準出力のJSONの`outcome`、`message`、`description`を引用ブロックで見せる
- `src/commands/up/internal_up.rs` — 手順12。`exec`で、コンテナの`/usr/local/wd/wd internal up <name> <SHA> <controlのリポ名> <controlのURL>`を、`up`と同じ`--workspace-folder`と`--config`で実行する。実行前にホストの1行を出す。コンテナが書いたものは、成功でも失敗でも引用ブロックで見せ、失敗では終了1で止まる
- `src/commands/up/precheck.rs` — `up`の前提検査。全件を集めてから、欠けたものを1件1行で報告する
- `src/commands/up/features.rs` — wdがdevcontainer.jsonに足すkitとエージェントのfeatureの参照と、controlがそれを挙げていないかの判定
- `src/commands/up/generate.rs` — 生成物の計算。compose.yaml、devcontainer.json、写すファイル、ハッシュ。controlの`devcontainer-lock.json`は、書くかどうかによらず写したファイルの列に入れてハッシュの対象にし、`Generated.lock`に分けて持つ。同じ入力から同じバイト列を作る
- `src/commands/up/inspect.rs` — controlのdevcontainer.jsonの検査。wdが決める項目に触れないこと
- `src/commands/up/jsonc.rs` — JSONCの読み取りと書き出し。位置とキーの順と数の表記を保って木に読み、固定の書式で書く
- `src/commands/up/sha256.rs` — SHA-256。生成物のハッシュに使う
- `src/commands/validate.rs` — `validate`サブコマンド
- `src/commands/internal.rs` — `wd internal <動詞>`の動詞のモジュールの宣言。動詞は`src/commands/internal/`に置き、動く場所はどれもコンテナの中
- `src/commands/internal/credential.rs` — `internal credential <操作>`。gitのcredential helper。`get`で、`protocol=https`かつ`host=github.com`のときだけ、発行ソケットのトークンを`username=x-access-token`と`password`で返す。それ以外の操作とhostには何も返さない
- `src/commands/internal/gh.rs` — `internal gh [<引数>…]`。`/wd/token.sock`がソケットとしてあれば、トークンを`GH_TOKEN`に載せ、無ければそのまま、実体の`gh`に`exec`で替わる。引数は`--version`のようなオプションも含めてそのまま渡し、終了コードと入出力は実体のものになる。`exec`がEACCESで失敗したら、execvpと同じに`PATH`の次の候補を試す
- `src/commands/internal/open.rs` — `internal open <instance> <purpose> [<リポ名>=pr:<N>…]`。引数を書式で検査し（purposeは1〜200文字で制御文字と改行が無く、先頭が`-`でもよい）、`.wd/workspace.yaml`を読み、`instances/<instance>/`があれば、lockが読めなければ止まり、`refs`が同じなら何も変えず0で終わり、違えば両方を表示して止まる。`pr:<N>`の指定は今は止める。全リポのbareが揃っていることを確かめ、全リポをfetchし、リポごとに基点（`origin/wt/<instance>`、無ければdefault_refのブランチ）と、そのパスのentryと、ローカルの`wt/<instance>`を、何も変えずに全部検査する。止める理由は全リポ分を集めて1つのエラーに並べ、`mkdir`の前に止まる。通ったら`mkdir`で名前を取り、リポごとにworktreeを作る（基点は読んだSHAで渡し、lockにも同じSHAを書く。残っているローカルの`wt/<instance>`は、基点に含まれていれば、検査で読んだcommitのままのときだけ`git update-ref`で基点に動かして`-B`無しで使い、含まれていなければ止まる。他のworktreeがチェックアウトしているときも止まる。そのパスのstaleなentryは、`internal up`と同じに扱う）。NOTES.md、`artifacts/`、CLAUDE.md、`.claude/`を書き、instance.lockを最後に一時ファイルからのrenameで置く。kitは、instanceを作る前に`open/kit.rs`が読む。`mkdir`の後で止まれば、この実行が作ったworktreeを`--force`で外し、`instances/<instance>/`を消す。外せなかったときは、外せなかったworktreeごとに消すコマンドと、ディレクトリを消すコマンドを、詳細15行の上限に余裕を残して足して報告し、ディレクトリは消さない。ブランチは消さない。ポート帯は割り当てず、lockに`port_base`と`refs`は書かない
- `src/commands/internal/open/kit.rs` — `/usr/local/wd/`のkitから、instanceのCLAUDE.mdと`.claude/`を作るファイルを読み、書く。`templates/CLAUDE.md`は必須で、無ければ止まる。`templates/.claude/`と`skills/`は無くてよく、`skills/`は`.claude/skills/`に置く。`.claude/`と`.claude/skills/`は、kitに何も無くても空で作る。CLAUDE.mdが`.claude/skills/`にあると書くためである。通常のファイルとディレクトリだけを取り、symlinkと他の種別は名指しして止まる（辿らない）。1ファイル1 MiBまで、実行ビットは残し、モードは0644と0755にする。`templates/`の下のファイルだけ、`{{instance}}`、`{{purpose}}`、`{{workspace}}`、`{{control}}`、`{{repos}}`を左から1回だけ置き換え（値の中の`{{…}}`は置き換えず、未知の`{{…}}`はそのまま残す）、`skills/`は写すだけにする。`{{purpose}}`はCLAUDE.mdにだけ置け、`templates/.claude/`のファイルにあれば、purposeが誰でも書ける題から来て、そこが設定とscriptなので、そのファイルを名指しして止まる。`templates/.claude/skills`と`skills/`の両方があれば止まる
- `src/commands/internal/pre_push.rs` — `internal pre-push <remote> <url>`。gitがhookの標準入力に渡す行の転送先のrefを読む（ローカルのrefだけが空白を含んでよい）。hookの環境の`GIT_DIR`が指すrepoの`origin/HEAD`が指すブランチへのpushを拒む。`--git-dir`でのpushでも、作業ディレクトリのrepoではなくpush先のrepoで判定するためである。`GIT_DIR`が無いときと、`origin/HEAD`が決まらないときは、どのpushも判定できないので拒む
- `src/commands/internal/up.rs` — `internal up <name> <SHA> <controlのリポ名> <controlのURL>`。引数を書式で検査し、`<name>`が`WD_WORKSPACE`と同じことと、`git`と`gh`と`tmux`がPATHにあることと、`git --version`が2.36以上であることと、発行ソケットに接続できることを確かめる。根は`/workspaces/<name>`で、controlのbareを揃えてfetchし、`<SHA>`の`workspace.yaml`を読んで検査し、repos[]の各リポのbareを揃えてfetchし、`core.hooksPath`を書き、instance.lockの`sha`に無いリポのworktreeを各instanceに足す（lockの保存で止まった跡で、instanceのブランチのworktreeがoriginにあるcommitで既にあれば、足さずにlockへ記録する。その後でディレクトリが消えていれば、残ったentryだけを`worktree remove`で忘れて足し直す。他のentryは触らない。detachedでoriginのdefault branchに無いcommitのentryは、commitを失うので止める）。repos[]から外れたリポは、dirtyと未pushが無いことと、読めたinstance以外のworktreeがbareに無いことを確かめて、worktreeとlockの記載とbareを除く。lockされたworktreeは何も除く前に止め、前の実行が残した`<リポ名>.git.removing`と`<リポ名>.git.making`を消すときは1行で知らせる。この確認は、リポごとの除去の直前と、bareを除く直前にもやり直し、instance.lockの記載は最後の確認を通るまで残す（止まっても、worktreeの起点のcommitが保存済みと数えられるため）。bareは`<リポ名>.git.removing`に改名してから消し、前の実行が残したものは次の実行で消す。bareは`<リポ名>.git.making`に作ってoriginを足し終えてから改名するので、originの無いbareは残らない。最後に、読んだ`workspace.yaml`のバイト列を`.wd/workspace.yaml`に写す
- `src/error.rs` — エラーの型。`wd internal`の動詞のエラーは、1行目の後の詳細を15行までにして、残りを`and N more`の1行で数える。ホストがコンテナの出力の最後の20行だけを見せても、1行目が残るためである。1行目は、コンテナ由来の値を切って短くし（ホストは1行を200文字で切る）、次の手順は続く行に書く。コンテナは呼び名を知らないので、`wd down`と`wd up`は「このworkspaceについてホストで」と書き、`WD_WORKSPACE`を案内に使わない
- `src/output.rs` — 標準出力と標準エラーへの書き込み。コンテナ由来の文字列を包む型と、引用ブロック
- `src/docker.rs` — `docker ps --no-trunc`でのcompose projectのコンテナの列挙。記録の5つのラベルとworking_dirのラベルはurlqueryで受け取り、未検証の型に包む
- `src/containers.rs` — compose projectのコンテナを、`com.docker.compose.project.working_dir`が自分のrootの`.devcontainer/`と一致するものと、別の場所のものに分ける。自分のrootのコンテナのラベルを記録として検査し、壊れたものがあれば止める。`up`と、呼び名で指すコマンドが使う。`down`のために、検査に通らないコンテナも分けて返せる
- `src/fs.rs` — ファイルシステムへの操作のラッパー
- `src/process.rs` — 外部コマンドの実行のラッパー。wdを別の実行ファイルに置き換える`replace_with`もここに置く。wdの環境の`GIT_`で始まる環境変数はgitにもdockerとdevcontainerにも渡さず、gitにはwdが置くものだけを渡す。コンテナの中のgit（`container_git`）だけは、生成composeが資格情報のhelperと`git@github.com:`の書き換えに使う`GIT_CONFIG_COUNT`と`GIT_CONFIG_KEY_<n>`と`GIT_CONFIG_VALUE_<n>`を残し、他の`GIT_`の変数は渡さない。端末では問わせない。devcontainerとdocker composeを呼ぶ実行は`compose_tool`を通し、環境変数`COMPOSE_PROJECT_NAME`を`wd-<呼び名>`に固定する。環境や、コンテナが書ける`.env`で変えられないためである。`PATH`は絶対パスのエントリだけにし、残らなければ外す。CLIが、コンテナが書ける作業ディレクトリで実行ファイルを探さないためである。`capture`（devcontainerとdockerとloginctlの呼び出し）も、作業ディレクトリを`/`にして`PATH`を同じように絞る。devcontainerの出力は流さず、標準出力の先頭と標準エラーの最後の行だけを持つ（空行に見える行は数えない）
- `src/exec.rs` — `devcontainer`に渡す`--workspace-folder`と`--config`のパスと、`devcontainer exec`の実行。コマンドは引数のまま渡し、シェルの文字列にしない。人が打つ`devcontainer exec`の1行も、ここでシェルの語に引用して作る。`/usr/local/wd/wd`の絶対パスもここにある
- `src/executable.rs` — `PATH`から実行ファイルを、順に全部挙げる。絶対パスでないエントリと、指定したディレクトリ（`gh`のshimの`/usr/local/wd`）にあるものは、別のパスやsymlinkで指していても挙げない。実行できるかは、所有者ならownerのビット、他人ならgroupかotherのビットで決める。groupはunsafeなしでは分からないので近似で、実際に実行できなければ呼び手が次を試す
- `src/location.rs` — コマンドが動いてよい場所の検査。`WD_WORKSPACE`の有無で判定する。コンテナのコマンドは、値が正準形であることも確かめる。コンテナの中の根`/workspaces/<name>`もここで決め、debugビルドだけが、テストのために`WD_TEST_WORKSPACES`で`/workspaces`を替えられる。kitの`/usr/local/wd`もここで決め、同じく`WD_TEST_KIT`で替えられる
- `src/config.rs` — `~/.config/wd/`の場所と、`config.yaml`の`root:`の読み書き
- `src/root.rs` — rootの解決と検査。`WD_ROOT`、`config.yaml`の順に決め、絶対パスで、`up`は`..`の成分を拒む。`init`は`..`のあるrootを、解決したパスにして`config.yaml`に書く。文字列のままのパスとrealpathの祖先に`.git`が無いこと
- `src/yaml.rs` — YAMLの共通の読み取り。1文書を、所有する木に読む
- `src/record.rs` — 生成物の記録のラベルの名前と、compose.yamlからの記録の読み取りと、5つの値の検査
- `src/scan.rs` — `workspaces/`の走査と、1つの呼び名の記録の読み出し。各ディレクトリの記録を読み、実体化済みのcontrolを見つける。`up`と、呼び名で指すコマンドが使う
- `src/args.rs` — 引数の読み取りのうち、workspaceを指すコマンドが共有するもの。引数がURLか呼び名かの判定（URLを受けないコマンドは、URLを「呼び名で指す」で止める）と、UTF-8の検査
- `src/name.rs` — 正準形の名前の検証済みの型
- `src/repo_url.rs` — URLの2形の検証済みの型と、そこから導く識別子
- `src/git_version.rs` — `git --version`の出力から(major, minor)を読む。`up`の前提検査（2.32以上）と`internal up`（2.36以上）が使う
- `src/commit_id.rs` — commitの40桁の16進数の検証済みの型
- `src/bare.rs` — コンテナの中の共有bare`repos/<リポ名>.git`。作成（`<リポ名>.git.making`に作ってoriginを足してから改名する）、originの識別子の照合（無いか違うとき、bareのworktreeが無ければ付け替えてリポ名と両方の識別子を知らせ、あれば直さず止まる）、fetch、commitの有無、commitの`workspace.yaml`の読み出し、worktreeの作成（ローカルのブランチの検査と、検査したcommitのときだけ動かす`update-ref`）と一覧と除去、そのパスのstaleなentryの検査と忘却、dirty（`git status`と、`.gitignore`だけを規則にした`git ls-files --others`のどちらかが1行でも出すこと）と未pushの判定。gitは`process::container_git`で打つ
- `src/instance.rs` — `instances/<instance>/`の列挙と、instance.lockの読み書き。`port_base`は、割り当てるtaskが入るまでlockに無くてよく、あれば100の倍数にする。新しいlockの作成（`created_at`はUTCで自前に書式化する）もここにある。名前が正準形でないエントリと、lockが読めないエントリは、名前と理由を添えて飛ばす。名前で探すときも、`instances/`がsymlinkなら止まる
- `src/ledger.rs` — 名義台帳の読み込みと、選んだエントリの検査。ファイルは開かず、中身を受け取る
- `src/control.rs` — controlのコピーの作成と、既にあるコピーを開くこと（`remote.origin.url`が無い途中のコピーは無いものとして作り直す）と、コピーの`remote.origin.url`の読み出しと、fetchと、`origin/HEAD`のworkspace.yamlと`.devcontainer/`の読み出し（`devcontainer-lock.json`は写すファイルと分けて`Devcontainer.lock`に持つ）。名義の型で、gitへの資格情報の渡し方を決める
- `src/control/devcontainer.rs` — `.devcontainer/`の`ls-tree`の出力の検査と、`cat-file --batch`の出力の分割。mode、パス名、個数と大きさの上限。controlの`.devcontainer/devcontainer-lock.json`も他の写すファイルと同じ表で検査し、個数と合計に数える。`devcontainer-lock.json/`の下のパスは止める（`devcontainer-lock.json`というファイルそのものは写す）
- `src/token.rs` — 発行ソケットに発行を頼むクライアント。トークンは表示しない型に包む。コンテナの中では、`/wd/token.sock`に`WD_IDENTITY`と`WD_TOKEN_REPOS`で頼む。debugビルドだけが、テストのために`WD_TEST_TOKEN_SOCKET`でソケットを替えられる
- `src/unwritable.rs` — compose.yamlの二重引用符の中に書けない文字の判定（制御文字、U+2028、U+2029、U+FFFE、U+FFFF）。rootの検査と、controlのdevcontainer.jsonの`image`と`build`の文字列と、発行ソケットのパスが使う
- `src/workspace.rs` — workspace.yamlのキー表と値の書式の検査、`control`の参照と一意性の検査
- `tests/` — 実行ファイルを子プロセスとして実行する結合テスト
- `about.toml`、`about.hbs` — リリースに同梱する依存の著作権表示の設定とテンプレート

サブコマンドのモジュールはそれを実装するtaskが`src/commands/`に、`issuer`はそれを実装するtaskが`src/`に足す。
