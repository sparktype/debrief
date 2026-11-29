# debrief onboarding

![debrief. Agents pick a line; a local daemon speaks it.](docs/images/banner.png)

debrief speaks text prepared by Codex, Claude Code, or Grok. A headless daemon plays the audio. Agents call MCP `speak`. Repair and host wiring can use MCP `install` or the shell install command. The Korean usage guide is [README.md](README.md).

## First installation

Version `0.8.4`. Install from Homebrew, then finish setup with `debrief install`:

```sh
brew install sparktype/tap/debrief
debrief install
# debrief install --codex --repair
# debrief install --claude
# debrief install --grok --repair
```

A source build needs the Rust toolchain (`rustup`):

```sh
git clone https://github.com/sparktype/debrief.git
cd debrief
cargo build --release
env -u HF_HUB_OFFLINE ./target/release/debrief install
```

A Homebrew install is not copied: LaunchAgent, MCP, and hooks run `/opt/homebrew/bin/debrief`. After `brew upgrade sparktype/tap/debrief`, run `debrief restart` (and `debrief install --repair` when the CHANGELOG says so). Coming from 0.8.3 or earlier, run `debrief install --repair` once: it moves `config.json` and the model to `~/.debrief`, rewires hooks and MCP, and removes the old `~/.local/bin/debrief` copy when it matches the install record. A source build copies the executable to `~/.local/bin/debrief`; the CLI commands below then need `~/.local/bin` on `PATH`. The tap still has `Formula/chorus.rb` for tag `v0.0.1`, which builds the previous `chorus` binary.

After `debrief install`:

1. Wait for the pinned Supertonic 3 model download and checksum verification.
2. LaunchAgent starts `debrief daemon` (or run `debrief start`).
3. Confirm MCP server `debrief` is registered for your host(s).
4. **Claude Code:** restart the app so `mcp__debrief__speak` and `mcp__debrief__install` appear. Skills: `~/.claude/skills/debrief-{install,speak}`.
5. **Grok:** run **`/mcps`** so `debrief__speak` and `debrief__install` appear. Skills: `~/.grok/skills/debrief-{install,speak}`. Use `search_tool` / `use_tool` when the host requires it. Side-effect hooks live in `~/.grok/hooks/debrief.json` (skip a stale briefing, fixed notices, a SessionStart `debrief restart` line when the daemon is down). They do not inject the turn-briefing paragraph — Grok discards an allowing hook’s stdout, so the contract stays on the skill and MCP. Outside your home directory, run `/hooks-trust` or those hooks stay debrief mute [on|off|toggle]
debrief session off|on|list|clear   # mute only the chat whose next prompt arrives within 5 minutes
debrief companion.
6. **Codex:** use `debrief install --codex --repair` for Codex only. MCP and hooks live in `$CODEX_HOME/config.toml` and `$CODEX_HOME/hooks.json` (default `~/.codex`); pass the same `CODEX_HOME` to install, doctor and uninstall. Shared skills remain in `~/.agents/skills`. If install or `debrief doctor` says the hook hash is missing, review debrief in `/hooks` (App: Review hooks). A matching hash prints no review line. One Codex profile per user is managed; uninstall using the previous profile before switching. The optional plugin contains skills only; update or disable older plugin copies to avoid duplicate hooks.
7. At the end of a user-visible turn the agent speaks once via MCP `speak`: what changed, then one next action. Silence only when the turn adds nothing new.

Repair without wiping unrelated host settings:

```sh
debrief install --repair
# or, when MCP already works:
#   Claude: mcp__debrief__install  { "hosts": ["claude"], "repair": true }
#   Grok:   debrief__install       { "hosts": ["grok"], "repair": true }
```

## Daily use

```sh
debrief status
debrief mode [normal|focus|quiet|verbose|night]
debrief mute [on|off|toggle]
debrief session off|on|list|clear   # mute only the chat that sends the next prompt within 5 minutes
debrief companion [on|off|toggle]
debrief skip [--all]
debrief replay [n]
debrief doctor
debrief start
debrief stop
debrief restart
```

- **Mode** — `normal` (default); `focus` / `quiet` / `night` suppress `priority=subagent`; quiet/night also lower volume ceilings; `verbose` includes subagent speech
- **Mute** — pause or restore speech
- **도우미 음성** — `debrief companion` turns companion-lane speech on or off (work lane still plays when mute is off)
- **skip / replay** — `skip` stops the current utterance (`--all` also clears the queue); submitting a new prompt in Claude, Codex, or Grok automatically drops that session’s earlier companion briefing (decision waits, notices, and other sessions stay); a Grok `StopCancelled` with `user_interrupt` does the same; `replay [n]` replays the last n played utterances (1–10, oldest first; memory only)
- **Earcons** — short tones before decision, attention, failure, and done notices. Set `"earcons": false` in `config.json` to turn them off; mute silences them too
- **doctor** — findings, including MCP wiring. The first matching recovery is `debrief install --repair` or `debrief start`
- **start / stop** — bootstrap an existing LaunchAgent, or disable and bootout it. Stop keeps the binary and the plist

Agents call MCP `speak`. Hosts spawn `/opt/homebrew/bin/debrief mcp` (source build: `~/.local/bin/debrief mcp`) after install. `debrief speak` is not a command.

## Configuration

Settings live in one file, `~/.debrief/config.json`; the model is in `~/.debrief/models`. The daemon reloads it on every utterance. Change it with the CLI. An invalid value is rejected before the file changes. A file that cannot be decoded falls back to defaults for that utterance: mode `normal`, mute off, companion on.

```sh
debrief mute on
debrief mode focus
debrief companion off
```

| Key | Command |
| --- | --- |
| `muted` | `debrief mute [on\|off\|toggle]` |
| `mode` | `debrief mode [normal\|focus\|quiet\|verbose\|night]` |
| `companionEnabled` | `debrief companion [on\|off\|toggle]` |

`volumeCeilings`, `categoryVoices`, and `voiceSpeeds` are stored in the same file. The CLI does not edit those maps. Playback uses the voice on each `speak` call. Companion playback follows the session rotation in `session-voices.json`. Work-lane role voices are the catalog in the README.

Host wiring is separate. `debrief install` writes absolute paths. `debrief install --repair` rewrites owned files and leaves a file alone when its digest no longer matches the install manifest.

| Host | Where | After install |
| --- | --- | --- |
| Claude Code | `~/.claude.json` | `mcpServers.debrief`. Restart Claude. |
| Claude Code | `~/.claude/settings.json` | start-family hooks |
| Claude Code | `~/.claude/skills/debrief-*` | setup, install, speak |
| Codex | `~/.codex/config.toml` and `~/.codex/hooks.json` | MCP plus hooks. Trust them in `/hooks` only when the current hash is missing. |
| Codex | `~/.agents/skills/` | the same three skills |
| Grok | `~/.grok/config.toml` | `[mcp_servers.debrief]`. Run `/mcps`. |
| Grok | `~/.grok/hooks/debrief.json` | Side-effect hooks only. No turn-briefing paragraph. `/hooks-trust` outside home. |
| Grok | `~/.grok/skills/` | the same three skills |

Limit a repair to one host with `--claude`, `--codex`, or `--grok`. When MCP already works, call `install` with `{ "hosts": ["claude"], "repair": true }`.

## Agent rules (all hosts)

- Spoken text is the agent’s job. At the end of each user-visible turn, speak once: **what changed**, then the one **next action** or wait.
- After writing, changing, or analyzing code, the next action names what you must verify yourself (behavior change, deletion, security or data path, an assumption, how to check or undo), so you keep code ownership and cognitive debt stays low. Trivial changes and subagents skip this.
- **Silence only** if nothing new and no next action. No file lists or checklists.
- Always pass `voice`, `speed`, and `volume`. Optional: `priority` (`main` default / `subagent`), `lane` (`companion` default / `work`), `emotion` (closed enum: sentence pauses, a softer volume for tired, and a soft cue — relieved laugh, warm breath, tired sigh; speed is never changed), `session` (host session id; keeps the companion voice), `intent` (`decision` only: the user must decide or approve; plays through quiet/night/companion-off, not mute).
- Follow the mode guidance Claude and Codex hooks append (focus: one sentence; quiet: short or silent, tagged `(mic)`, `(dnd)`, or `(dnd, mic)` when a restriction raised quiet; night: decisions only; muted: do not call speak). Grok hooks do not deliver that paragraph. Grok reads `mode`, `muted`, and `reason` (only when the microphone or Do Not Disturb raised the mode) from the speak reply.
- Companion voice rotates across F1–M5, one voice per session. Pass `session` with the host session id so that chat keeps its voice. Speed ~0.93, volume ~0.85. Work lane keeps the voice you pass. Subagents do not brief the user, but speak once when their work is done: `priority=subagent`, `lane=work`, one fact.
- Do not put speech JSON or HTML comments in the chat body.
- Mute, mode, companion, replay, and diagnostics: `debrief mute`, `debrief session off`, `debrief mode`, `debrief companion`, `debrief skip`, `debrief replay`, `debrief doctor`.
