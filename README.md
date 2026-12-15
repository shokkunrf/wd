# wd

[日本語](docs/README.ja.md)

This is wd 2. wd 1, the shell script that managed git worktrees, is described in [the README of the branch v1](https://github.com/shokkunrf/wd/blob/v1/README.md).

wd brings up a development container for a workspace and opens instances in it. A workspace is a set of repositories that `workspace.yaml` in a control repository defines. An instance is a working area for one task: it has a git worktree of every repository of the workspace and a Claude Code session that you can reach from a phone or a browser.

wd is a single static executable for Linux x86_64. In the container, git and `gh` push and open pull requests with GitHub App tokens that a service on the host issues.

## Install

```sh
curl -fsSL https://github.com/shokkunrf/wd/releases/download/v2.0.0/install.sh | sh
```

To install somewhere other than `/usr/local/bin`, create the directory and run `curl … | WD_INSTALL_DIR=<dir> sh`. What else the host needs is in [the runbook](docs/runbook.md).

## Usage

```
wd init --root <dir>                     Create the root and a template of the identity ledger
wd validate [<file>]                     Check workspace.yaml
wd up <URL> --identity <key> [--name <name>]
                                         Bring up the workspace of a control repository
wd up <name> [--identity <key>]          Bring it up again
wd down <name> [--force]                 Remove the workspace's containers and network
wd open <name> <instance>                Create or reopen an instance and start its Claude Code session
```

Before the first `wd up`, run `wd init`, install the token service, create a GitHub App and write the identity ledger. After `wd up`, log in to Claude Code in the container before `wd open`. The steps are in [the runbook](docs/runbook.md).

## Documentation

The documents are in Japanese.

- [docs/runbook.md](docs/runbook.md): setting up the host and running wd
- [docs/design/workspace-spec.md](docs/design/workspace-spec.md): the specification of workspaces and the commands
- [docs/design/instance-spec.md](docs/design/instance-spec.md): the specification of instances

## License

MIT
