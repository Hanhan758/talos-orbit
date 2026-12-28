---
name: orbit
description: Read-only macOS storage, AI ecosystem cache audit, session depth diagnostics, and dev port inspection powered by TALOS Orbit CLI & MCP. Use when the user asks to check Mac disk bloat, audit AI desktop/agent caches (Doubao, ChatGPT, Claude, Cursor, Codex, Antigravity, DeepSeek Harness, WorkBuddy, Ollama, etc.), inspect local listening ports, or check dev toolchains on macOS. Never deletes files directly — always hands off cleanup confirmation to TALOS Orbit.app.
license: Source-Available-Non-Commercial
compatibility: macOS 14+ (Apple Silicon) with TALOS Orbit installed via Homebrew (`orbit`) or `/Applications/TALOS Orbit.app`.
---

# TALOS Orbit Agent Skill

Use TALOS Orbit as a **strictly read-only diagnostic companion** on macOS. It helps users understand which AI desktop apps, coding agents, local models, or developer caches are consuming disk space — without ever risking conversation memories, knowledge bases, credentials, or model weights.

## 1. Locate Engine Binary

Check `orbit` in `PATH` first; if unavailable, fall back to the bundled engine inside `/Applications/TALOS Orbit.app`:

```bash
ORBIT_BIN="$(command -v orbit || echo '/Applications/TALOS Orbit.app/Contents/Resources/Tools/talos-orbit-engine')"
```

If neither exists, guide the user to install via Homebrew:

```bash
brew tap Hanhan758/talos-orbit https://github.com/Hanhan758/talos-orbit
brew install --cask talos-orbit
```

## 2. Read-Only Diagnostic Commands

| User Intent | Command |
| :--- | :--- |
| Check overall Mac CPU / RAM / free disk | `"$ORBIT_BIN" status --json` |
| Audit all 64+ AI apps & agents (safe vs protected) | `"$ORBIT_BIN" ai-audit --json` |
| Inspect Codex / Cursor session media bloat | `"$ORBIT_BIN" ai-depth --json` |
| Preview safely cleanable caches | `"$ORBIT_BIN" clean --dry-run --json` |
| Preview uninstalled app leftovers | `"$ORBIT_BIN" orphans --dry-run --json` |
| Inspect listening dev / Agent / MCP ports | `"$ORBIT_BIN" ports --json` |
| Inspect local Git worktrees & branch status | `"$ORBIT_BIN" projects-audit --path <dir> --json` |
| Check installed dev toolchains (invokes local tools' `--version`) | `"$ORBIT_BIN" tools --json` |

> All CLI aliases above (`clean`, `orphans`, `ai-audit`, `ports`, `tools`) with `--json` run on the zero-write read-only path: they never create keys, write `plans/`, or return `planId` / `stopToken`. `--dry-run` is kept as a compatibility no-op. Note that `orbit tools --json` invokes `--version` on local developer tools to read version info.

## 3. MCP Integration (`orbit mcp`)

To give an AI host persistent **zero-write, strictly read-only** access to all 7 diagnostic tools (`orbit_status`, `orbit_ai_audit`, `orbit_ai_depth`, `orbit_clean_preview`, `orbit_orphans_preview`, `orbit_ports`, `orbit_tools`; never creates keys, `planId`, or `stopToken` — note that `orbit_tools` invokes local tools' `--version`), register:

```json
{
  "command": "/Applications/TALOS Orbit.app/Contents/Resources/Tools/talos-orbit-engine",
  "args": ["mcp"]
}
```

## 4. Safety Guardrails (Mandatory)

- **Never delete files via shell (`rm`, `trash`) on Orbit's behalf.**
- **Always separate Safe Cache (`safeCache`) from Protected Assets (`protectedAsset`)** when reporting results to the user in plain language.
- When the user decides to reclaim space, open the native GUI (`open "/Applications/TALOS Orbit.app"`) so the user can review checkboxes and confirm moving items to Trash safely.
