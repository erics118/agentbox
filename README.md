# agentbox

Run coding agents (including Claude Code and Codex) inside an isolated `smolvm`
microVM — one guest kernel per project, default-deny network egress with an
explicit allowlist, and your host config never mounted or read.

agentbox is a thin policy layer that drives the `smolvm` CLI: it creates a
persistent per-project machine from a prebuilt image, keeps the VM running, and
`exec`s the agent directly in it — so the first run is the only slow one.

## Prerequisites

- macOS with the `smolvm` CLI installed and on `PATH` (e.g. `~/.local/bin/smolvm`).
  agentbox shells out to it for everything (no daemon, no embedded library).
- Auth: on first use in a project you log in inside the sandbox (e.g.
  `claude login` for `claude`). It persists in that project's machine
  overlay, so subsequent runs don't prompt. Your host `~/.claude` is never used.

## Usage

    agentbox run claude --project /path/to/project -- [agent args…]
    agentbox run codex --project /path/to/project -- [agent args…]
    agentbox shell claude --project /path/to/project
    agentbox stop claude --project /path/to/project
    agentbox recreate claude --project /path/to/project --force
    agentbox delete claude --project /path/to/project --force

Everything after `--` is passed verbatim to the agent (model-agnostic); the
`agents.toml` profile supplies the image + sandbox policy. The first `run` per
project creates and starts the machine (pull + boot); later runs `exec` into the
already-running VM and open in well under a second. `stop` shuts the VM down
(storage is kept, so the next `run` is a quick restart).

The machine name includes a fingerprint of its image, environment, command, and
network policy. If any of those change, `run` refuses to reuse stale state and
requires an explicit `recreate --force`. Recreating or deleting removes login
state stored inside that project's VM.

`shell` opens `/bin/bash` inside the same project machine as the image's default
non-root user, with the project available at `/workspace`.

## What's sandboxed

| Aspect                         | Status                                                                                                                                                                                                                                                                                       |
| ------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Filesystem                     | Only `/workspace` (your project, RW) is mounted into the guest. `~/.ssh`, `~/.aws`, other projects — not mounted, unreachable, including via symlinks.                                                                                                                                       |
| Network egress                 | Default-deny. Only the profile's `allow_hosts` (e.g. `api.anthropic.com`) + OCI registry hosts (for the image pull) are reachable — enforced host-side by smolvm, including DNS (disallowed names → NXDOMAIN regardless of resolver).                                                        |
| Agent config/auth              | Host `~/.claude` is **never mounted, copied, or read**. The agent manages its own config/auth/history inside the guest, persisted across runs in the per-project machine overlay. A compromised session's state stays in that overlay — it cannot reach your host config or another project. |
| Sandbox policy (`agents.toml`) | Baked into the binary; the agent never sees it and can't modify it.                                                                                                                                                                                                                          |

## The prebuilt image

`claude` and `codex` run from digest-pinned prebuilt images
(`ghcr.io/erics118/agentbox-claude` and
`ghcr.io/erics118/agentbox-codex`) as the non-root `node` user. Image recipes
live in `~/dev/agentbox-images`.

To use your own image, override the profile in
`$XDG_CONFIG_HOME/agentbox/agents.toml` (or `~/.config/agentbox/agents.toml`).
Per-key overrides apply to built-in agents, so changing just `base_image` is
enough; a brand-new agent name needs a complete profile.

v0.1 profiles support only `binary`, `args`, `base_image`, `env`, and
`allow_hosts`. Unknown fields are errors. Images are expected to contain the
agent already; runtime install scripts and host-secret injection are not
implemented.

## What's not sandboxed / deferred

- **Durable agent state by design.** Config/auth/history persist in the per-project
  machine overlay (not ephemeral). A compromised session can leave durable state
  in _that overlay_ — but never in your host `~/.claude`. A deliberate convenience
  tradeoff for a personal runner (see `doc/threat_model.md` #4).
- **Warm machines stay running** until `agentbox stop` (no daemon, no idle
  timeout yet). That's the cost of fast reopens.
- No standalone `agentbox.yaml` per-project policy yet — mounts/network come from
  `agents.toml` + `--project` (see `doc/SPEC.md`).
