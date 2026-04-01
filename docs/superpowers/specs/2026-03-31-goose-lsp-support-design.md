# Goose LSP Support — Design Spec

**Date:** 2026-03-31
**Status:** Draft
**Approach:** Native Rust platform extension (Approach A)
**Reference implementation:** OpenCode (`packages/opencode/src/lsp/`)

## Overview

Add Language Server Protocol support to Goose as a native platform extension, giving the LLM semantic code navigation (go-to-definition, find-references, hover, call hierarchy) and automatic diagnostic feedback after edits. Ported from OpenCode's proven implementation, adapted to Goose's Rust/tokio architecture.

## Motivation

Without LSP, Goose relies on text search (grep) to navigate code. This is imprecise — it can't distinguish same-named symbols in different scopes, misses dynamic references, and requires the LLM to read and reason about files to understand structure. LSP provides a semantic graph that is scope-aware, precise, and cheap (no LLM tokens burned on reasoning about code structure).

The highest-value feature is **automatic diagnostic injection**: after every edit, the LLM immediately sees type errors without running the compiler or making a separate tool call. This tightens the edit-feedback loop significantly.

OpenCode has shipped this for months with 36 language servers. The protocol is standardized — one client talks to all servers.

## Architecture

### New module: `crates/goose/src/lsp/`

Three files:

#### `client.rs` — Single LSP server connection

- Spawns a language server as a child process via `tokio::process::Command`
- Communicates over stdio using JSON-RPC (LSP standard transport)
- Uses `lsp-types` crate for protocol type definitions
- Handles:
  - `initialize` / `initialized` handshake
  - `textDocument/didOpen` and `textDocument/didChange` (full-text sync)
  - `textDocument/publishDiagnostics` notification handler (stores diagnostics in a `HashMap<PathBuf, Vec<Diagnostic>>`)
  - Graceful shutdown (`shutdown` request + `exit` notification + process kill)
- Maintains a version counter per file for change notifications
- Diagnostic waiting: subscribe to diagnostic events with 150ms debounce + 3s timeout (allows servers to send syntax then semantic diagnostics)

#### `server.rs` — Declarative server definitions

Each server is a struct implementing `LspServerInfo`:

```rust
pub struct LspServerInfo {
    pub id: &'static str,
    pub extensions: &'static [&'static str],
    pub root_finder: fn(file: &Path) -> Option<PathBuf>,
    pub spawn: fn(root: &Path) -> Option<Child>,
}
```

Port all 36 servers from OpenCode:
- TypeScript, Deno, Vue, ESLint, Oxlint, Biome, Svelte, Astro, Prisma
- Pyright, Ty
- Gopls, RustAnalyzer, Clangd, JDTLS, KotlinLS, Rubocop, CSharp, FSharp, SourceKit
- ElixirLS, Zls, YamlLS, LuaLS, PHPIntelephense, Dart, Ocaml, BashLS
- TerraformLS, TexLab, DockerfileLS, Gleam, Clojure, Nixd, Tinymist, HLS

Each server definition: check if binary exists via `which::which()`, spawn with correct args, define file extensions and root-finding logic (nearest `package.json`, `go.mod`, `Cargo.toml`, etc.).

**No auto-download.** If the binary isn't installed, log a message and skip. Users manage their own toolchains.

#### `mod.rs` — Client pool coordinator

- Manages active clients, keyed by `(server_id, project_root)`
- Lazy spawning: first file touch for a matching extension triggers server startup
- Deduplication: tracks inflight spawn futures to prevent double-spawning
- Broken server tracking: `HashSet<String>` — no retry within session
- Public API:
  - `touch_file(path, wait_for_diagnostics)` — notify relevant servers of file changes
  - `diagnostics() -> HashMap<PathBuf, Vec<Diagnostic>>`
  - `definition(file, line, character) -> Vec<Location>`
  - `references(file, line, character) -> Vec<Location>`
  - `hover(file, line, character) -> Option<HoverContents>`
  - `document_symbol(file) -> Vec<DocumentSymbol>`
  - `workspace_symbol(query) -> Vec<SymbolInformation>`
  - `implementation(file, line, character) -> Vec<Location>`
  - `incoming_calls(file, line, character) -> Vec<CallHierarchyIncomingCall>`
  - `outgoing_calls(file, line, character) -> Vec<CallHierarchyOutgoingCall>`
- Graceful shutdown on session end

### Platform Extension: `lsp`

Registered in `platform_extensions/mod.rs`:
- Name: `lsp`, default enabled, unprefixed tools
- Implements `McpClientTrait`

#### Single `lsp` tool with operation enum

Parameters:
| Name | Type | Description |
|------|------|-------------|
| `operation` | enum | `goToDefinition`, `findReferences`, `hover`, `documentSymbol`, `workspaceSymbol`, `goToImplementation`, `incomingCalls`, `outgoingCalls` |
| `file_path` | string | Absolute or relative path to file |
| `line` | int | 1-based line number |
| `character` | int | 1-based character offset |

Returns JSON in `CallToolResult.content`. Single tool with enum keeps the LLM's tool list clean and parameters are identical across operations.

### Diagnostic Integration into Edit/Write

In `developer/edit.rs`, after a successful edit:

1. `lsp::touch_file(path, true)` — notify servers, wait for diagnostics
2. `lsp::diagnostics()` — get errors for edited file
3. Filter to ERROR severity only
4. Append to tool result:
   ```
   LSP errors detected:
   <diagnostics file="path">
   ERROR [42:15] 'foo' is not defined
   ERROR [58:3] Type 'string' is not assignable to type 'number'
   </diagnostics>
   ```
5. Cap at 20 diagnostics per file

Same integration in `write` tool path.

**Fallback:** If no LSP server available for the file type, skip silently. Edit/write tools work exactly as today.

### User Configuration

Users can add custom servers or disable built-ins via Goose config:

```toml
[lsp.custom-linter]
command = ["./my-lsp", "--stdio"]
extensions = [".custom", ".xyz"]
env = { LOG_LEVEL = "debug" }

[lsp.typescript]
disabled = true
```

Custom servers require `extensions`. Built-ins already know their extensions and can be overridden or disabled.

## What We're NOT Building

- **No auto-download of language servers.** Users install their own toolchains.
- **No rename/refactor tool.** `textDocument/rename` has too much blast radius for v1. The LLM can use `findReferences` + `edit` instead.
- **No code actions / auto-fix.** Same reasoning — too much implicit file modification.
- **No completion / signature help.** Editor features, not useful for an agent writing whole blocks.
- **No auto-restart of crashed servers.** Broken servers stay broken for the session. Prevents crash loops and masks real problems.

## Dependencies

New Rust crate dependencies:
- `lsp-types` — LSP protocol type definitions
- `which` — binary detection (may already be in the dependency tree)
- `tokio` — already used throughout Goose

No new external process dependencies. JSON-RPC over stdio implemented with `serde_json` + tokio `BufReader`/`BufWriter` on the child process's stdin/stdout, framed with `Content-Length` headers per the LSP base protocol spec.

## Key Design Decisions

1. **Single `lsp` tool vs. 9 separate tools** — Single tool with enum. Less noise in the LLM context, identical parameters across operations.
2. **Diagnostic injection vs. separate diagnostic tool** — Injection into edit/write results. The LLM shouldn't need to ask for errors; it should see them immediately.
3. **No auto-download** — Keeps Goose from reaching out to the internet unexpectedly. Simpler, more predictable.
4. **No retry on crash** — Matches OpenCode's design. A crashing server would just crash again.
5. **Port all 36 servers** — Each is ~20-50 lines of declarative config. The marginal cost per server is trivial; the value is broad language coverage out of the box.
