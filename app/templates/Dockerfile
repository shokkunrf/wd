FROM debian:trixie-slim

# wd needs ca-certificates, curl, gh and git. With `agent: claude` in workspace.yaml, add tmux.
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl gh git \
 && rm -rf /var/lib/apt/lists/*

# The user that devcontainer.json names. The devcontainer CLI gives it the UID of the user on the host.
RUN useradd --create-home --shell /bin/bash developer
