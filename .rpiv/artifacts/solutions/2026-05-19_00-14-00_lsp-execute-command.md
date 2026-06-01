---
date: 2026-05-19T00:14:00-0400
author: tim_vergenz
commit: c3951af24f
branch: main
repository: zed
topic: "Support executing LSP commands (workspace/executeCommand) from the editor UI"
confidence: high
complexity: low
status: ready
tags: [solutions, lsp, command-palette, picker, project, editor]
last_updated: 2026-05-19T00:14:00-0400
last_updated_by: tim_vergenz
---

# Solution Analysis: Support executing LSP commands (workspace/executeCommand)

**Date**: 2026-05-19T00:14:00-0400
**Author**: tim_vergenz
**Commit**: c3951af24f
**Branch**: main
**Repository**: zed

## Research Question

GitHub issue [zed#13756](https://github.com/zed-industries/zed/issues/13756) — provide a user-invokable interface for arbitrary LSP commands advertised by language servers via `ServerCapabilities.execute_command_provider.commands`. Helix and VSCode both expose this; Zed currently only dispatches `workspace/executeCommand` indirectly via code-action / code-lens / formatter flows.

## Summary

**Problem**: Zed has no user-facing entry point for arbitrary LSP-server-advertised commands. The `workspace/executeCommand` plumbing exists (used internally) but is unreachable from the editor UI.
**Recommended**: **Option 4 — Hybrid: static `lsp::ExecuteCommand` action + fuzzy picker**. One statically-defined workspace action opens a fuzzy picker over the active buffer's running servers' advertised commands; the same action surfaces automatically in the command palette.
**Effort**: Low (~370 LOC new, ~30–60 LOC modified in `lsp_store.rs`, plus ~150–250 LOC tests).
**Confidence**: High — four direct precedents in core crates (`ToggleFileFinder`, `ToggleProjectSymbols`, `ToggleOutline`, `OpenRecent`); no novel GPUI mechanics required.

## Problem Statement

**Requirements:**
- A user can invoke any command listed in `execute_command_provider.commands` of a running language server attached to the active buffer.
- The mechanism is discoverable without memorising server-specific command strings (issue cites Helix's `:lsp-workspace-command`).
- Works for the local-project case at minimum; collab/remote can be a follow-up.

**Constraints:**
- Hard: must not regress existing internal `workspace/executeCommand` paths (code actions at `crates/project/src/lsp_store.rs:2203`, formatting at `:3163`, apply-code-action at `:5624`).
- Hard: cannot rely on runtime registration of named GPUI actions — actions are collected via `inventory::submit!` before `main` (`crates/gpui/src/action.rs:282-291`).
- Soft: feature should reuse the existing modal-picker pattern used by file finder, project symbols, outline, and recent projects.
- Soft: empty `arguments` is acceptable for the v1 dispatch (matches Helix's default behaviour for `:lsp-workspace-command`).

**Success criteria:**
- `editor` / `workspace` action `lsp::ExecuteCommand` opens a picker.
- Picker entries match server-advertised commands for the active buffer's running servers.
- Confirm dispatches `workspace/executeCommand` with the selected command id and empty `arguments`.
- Entry appears in the command palette automatically (no additional palette wiring).
- A `FakeLanguageServer`-based test asserts `lsp::request::ExecuteCommand` is issued exactly once with the selected `command`.

## Current State

**Existing implementation:**
Zed already drives `workspace/executeCommand` from three private locations, all coupled to surrounding code-action / formatting state:

- `crates/project/src/lsp_store.rs:2203-2211` — inside `LocalLspStore::execute_code_action_kind_locally` (formatter loop, with `last_workspace_edits_by_language_server` bookkeeping).
- `crates/project/src/lsp_store.rs:3163-3172` — inside `deserialize_workspace_edit` (post-edit command execution).
- `crates/project/src/lsp_store.rs:5624-5631` — inside `apply_code_action` local branch.

A grep for `pub fn execute_command` / `pub async fn execute_command` across `crates/project` returns **no matches** — there is no reusable helper. The capability-read pattern is well-established:

```rust
let available_commands = server.capabilities()
    .execute_command_provider
    .as_ref()
    .map(|options| options.commands.as_slice())
    .unwrap_or_default();
```
(`crates/project/src/lsp_store.rs:2170-2176`, mirrored at `:3143`, `:5597`, and `crates/project/src/lsp_command.rs:2693-2700`.)

Capabilities can mutate at runtime — `execute_command_provider = Some(options)` at `lsp_store.rs:12665` and `= None` at `lsp_store.rs:13000`. The picker must snapshot at open time (same pattern as `project_symbols`).

**Relevant patterns:**
- **Workspace-scoped picker via `register_action` + `toggle_modal`**: `crates/language_selector/src/language_selector.rs:42-65` — closest structural analogue (read state from active buffer → enumerate candidates → fuzzy match → confirm dispatches a project-level call). ~330 lines including tests.
- **Static action → modal picker**: `crates/project_symbols/src/project_symbols.rs:20-32`, `crates/file_finder/src/file_finder.rs:95-122`, `crates/outline/src/outline.rs:23-76`, `crates/recent_projects/src/recent_projects.rs:401-450`. Four direct precedents.
- **Action registration**: `actions!(namespace, [ActionName])` collected via `inventory::submit!` at compile time (`crates/gpui/src/action.rs:282-291`, expansion in `crates/gpui_macros/src/register_action.rs:41-43`).
- **Per-buffer server enumeration**: `LocalLspStore::language_servers_for_buffer` at `crates/project/src/lsp_store.rs:1407-1420` returns running `(adapter, server)` pairs — used 8 places in-tree.
- **Capability-change handling**: `lsp_store.rs:12665` and `:13000` show capability mutation; picker snapshots are safe because the modal is short-lived.

**Integration points:**
- `crates/project/src/lsp_store.rs` — add `pub fn execute_command(&self, buffer, server_id, command, arguments, cx) -> Task<Result<...>>`. ~40–80 LOC including optional upstream-client (proto) branch; ~25–40 LOC if gated to local-only for v1.
- New crate `crates/lsp_command_selector/` (or housed in `crates/language_tools/`) — picker view + delegate, modeled on `crates/language_selector`.
- `crates/zed_actions/src/lib.rs` or `crates/workspace/src/workspace.rs` — `actions!(lsp, [#[action(name = "Execute")] ExecuteCommand])`. ~5 LOC.
- App init site (alongside `project_symbols::init` and peers) — one `init(cx)` call.
- `assets/keymaps/default-*.json` — optional default keybinding.

## Solution Options

### Option 1: Picker modal (Helix-style)

**How it works:**
Define a workspace action `lsp::ExecuteCommand` that opens a `Picker<ExecuteLspCommandDelegate>` over the active buffer's running servers' advertised commands. Confirm dispatches `workspace/executeCommand` with empty arguments.

**Pros:**
- Three directly reusable picker templates (`language_selector`, `theme_selector`, `recent_projects`); `language_selector` is a near-exact shape match.
- Existing test machinery — `FakeLanguageServer::set_request_handler::<lsp::request::ExecuteCommand, _, _>` already used in five places (`crates/editor/src/editor_tests.rs:17692-17702` is the canonical example).
- No GPUI internals touched.

**Cons:**
- Requires a new public `execute_command` helper on `LspStore`; the three existing call sites are entangled with surrounding code-action / formatting state and aren't factored as a helper.
- Arbitrary commands won't automatically register their resulting `workspace/applyEdit` responses in a `ProjectTransaction` (the three existing sites all manage `last_workspace_edits_by_language_server`). Acceptable for v1 if commands either return no edits or apply them directly via `applyEdit`.
- The action exists in keymap-land but isn't discoverable from the command palette unless the user already knows the action name.

**Complexity:** Low (~3–5 days)
- Files to create: 2 (~330 lines, modeled on `language_selector`)
- Files to modify: 3 (~30–60 lines in `lsp_store.rs`, ~5 lines glue, optional keymap)
- Risk level: Low

### Option 2: Dynamic command-palette registration

**How it works:**
For each running language server, dynamically register its advertised `execute_command_provider.commands` as Zed actions so they appear directly in the command palette (cmd-shift-p).

**Pros:**
- Maximum discoverability — every command appears as a first-class palette entry.
- No new UI surface to design.

**Cons:**
- **Blocking architectural mismatch.** Zed actions are statically registered: `crates/gpui/src/action.rs:282-291` declares `inventory::collect!(MacroActionBuilder);` and `ActionRegistry::load_actions` iterates `inventory::iter::<MacroActionBuilder>` exactly once at `App` creation. `ActionRegistry::insert_action` is `pub(crate)`. Action identity is the Rust `TypeId`, which cannot be minted at runtime.
- The viable fallback is `GlobalCommandPaletteInterceptor` (`crates/command_palette_hooks/src/command_palette_hooks.rs:117-150`) — a single global hook currently owned by vim's `:`-command interceptor (`crates/vim/src/state.rs:785`). Composing two interceptors requires a ~30-LOC refactor of `command_palette_hooks` from `Option<Handler>` to `Vec<Handler>` plus merge logic in `crates/command_palette/src/command_palette.rs:294-322`.
- Even via the interceptor, every dispatched item must still target a real statically-typed action — so this collapses into "use a parameterized `lsp::ExecuteCommand { server_id, command }` action and use the interceptor to synthesise palette entries", which is structurally a worse-typed Option 4.

**Complexity:** Medium–High (~1–2 weeks given the interceptor refactor)
- Files to modify: gpui (only under strict interpretation), `command_palette_hooks`, `command_palette`, `lsp_store`, plus vim coexistence.
- Risk level: **High** — touches load-bearing gpui internals or core palette infrastructure.

### Option 3: Code-actions menu extension

**How it works:**
Append a "Workspace commands" virtual section to the existing code-actions menu (bound to `editor::ToggleCodeActions`). Each entry corresponds to a server-advertised command; selecting one executes via `workspace/executeCommand` with empty args.

**Pros:**
- `CodeActionsItem` (`crates/editor/src/code_context_menus.rs:1785-1792`) is already a discriminated union of `Task`, `CodeAction`, `DebugScenario` — virtual entries are first-class. Adding `WorkspaceCommand` is structurally clean.
- The LSP `Command`-execution pathway is already wired through `confirm_code_action` → `try_handle_client_command` / `apply_code_action` (`crates/editor/src/code_actions.rs:184-260`).

**Cons:**
- **Semantic mismatch.** Every existing menu source is buffer-position-scoped (code actions filtered by `point_range` at `code_actions.rs:117-122`; runnables keyed by `(buffer_id, buffer_row)` at `:62`; menu tied to `buffer: Entity<Buffer>` at `code_context_menus.rs:1814`). `execute_command_provider.commands` is workspace-scoped.
- Many real-world commands (e.g. `_typescript.applyRefactoring`, rust-analyzer's internal handlers) are intended only as callbacks for server-issued `Command` payloads with specific `arguments`. Surfacing them in a position-scoped menu with empty args will **misbehave silently** for many users.
- Breaks the `quick_launch` heuristic at `code_actions.rs:131-138` (auto-fires when exactly one entry).
- Floods the menu — projects with LSPs will never have an "empty code actions" state.

**Complexity:** Low (~3–4 days mechanical work)
- Files to modify: 3 (`crates/editor/src/code_context_menus.rs`, `crates/editor/src/code_actions.rs`, `crates/project/src/lsp_store.rs`); ~110–190 LOC.
- Risk level: Medium (semantic / UX regression risk).

### Option 4: Hybrid — picker + static palette shortcut (RECOMMENDED)

**How it works:**
Identical to Option 1 (workspace action `lsp::ExecuteCommand` opens a `Picker<ExecuteLspCommandDelegate>`), but the action is defined in `zed_actions` so it surfaces automatically in the command palette. No dynamic registration needed; the picker provides the fuzzy-search UX over commands; the palette provides discoverability of the picker itself.

**Pros:**
- **Four direct precedents** in core crates — all use the exact "static action → `workspace.toggle_modal` → `Picker`" backbone:
  - `workspace::ToggleProjectSymbols` (`crates/workspace/src/workspace.rs:455-462` → `crates/project_symbols/src/project_symbols.rs:24-30`)
  - `workspace::ToggleFileFinder` (`crates/workspace/src/workspace.rs:464-471` → `crates/file_finder/src/file_finder.rs:95-122`)
  - `zed_actions::outline::ToggleOutline` (`crates/zed_actions/src/lib.rs:697-704` → `crates/outline/src/outline.rs:23-76`)
  - `projects::OpenRecent` (`crates/zed_actions/src/lib.rs:598-605` → `crates/recent_projects/src/recent_projects.rs:401-450`)
- Command palette auto-discovers the action — `crates/command_palette/src/command_palette.rs:103-110` enumerates all registered action names and filters via `CommandPaletteFilter::is_hidden`. No additional palette wiring needed.
- No GPUI internals touched. No interceptor contention with vim.
- Only ~15–25 LOC over Option 1 (the action struct + `init` call).
- Same low test cost as Option 1.

**Cons:**
- Discoverability is one level less direct than Option 2's hypothetical "every command in the palette" — user sees "LSP: Execute command…" rather than the command name directly. In practice this matches how `ToggleProjectSymbols` and `ToggleFileFinder` already work.
- Same `last_workspace_edits_by_language_server` bookkeeping gap as Option 1.

**Complexity:** Low (~3–5 days)
- Files to create: 2 (~330 lines picker, modeled on `language_selector`)
- Files to modify: 4 (~30–60 lines in `lsp_store.rs`, ~5 lines for action + `init`, optional keymap)
- Risk level: Low

## Comparison

| Criteria         | Option 1 (Picker) | Option 2 (Dyn palette) | Option 3 (Code-actions) | Option 4 (Hybrid) |
| ---------------- | ----------------- | ---------------------- | ----------------------- | ----------------- |
| Complexity       | L                 | M–H                    | L                       | L                 |
| Codebase fit     | H                 | L (architectural block)| M (UX mismatch)         | **H**             |
| Risk             | L                 | H                      | M                       | L                 |
| Discoverability  | M (keymap only)   | H (theoretical)        | M (in actions menu)     | **H** (palette)   |
| Precedent count  | 3                 | 0 (vim is single-slot) | 0 for workspace cmds    | **4**             |

## Recommendation

**Selected:** Option 4 — Hybrid picker + static palette shortcut.

**Rationale:**
- Four direct precedents in core crates (`ToggleFileFinder`, `ToggleProjectSymbols`, `ToggleOutline`, `OpenRecent`) all use the exact static-action → modal-picker shape. The proposed work is canonical, not novel.
- Command palette discoverability comes for free — `crates/command_palette/src/command_palette.rs:103-110` already enumerates registered actions; no extra wiring.
- Only ~15–25 LOC of incremental cost over the bare picker (Option 1) for substantially better UX.
- No GPUI internals, no `command_palette_hooks` refactor, no contention with vim's interceptor.
- The `language_selector` (`crates/language_selector/src/language_selector.rs`) is a near-exact structural template, including its 330-line size.

**Why not alternatives:**
- **Option 1**: same picker work, but discoverability is keymap-only — user must already know the action name. Option 4 dominates strictly at trivial extra cost.
- **Option 2**: blocked by `inventory`-based static action registration (`crates/gpui/src/action.rs:282-291`) and by `GlobalCommandPaletteInterceptor` being a single slot currently held by vim. The viable fallback (interceptor + parameterised action) is structurally a more fragile variant of Option 4.
- **Option 3**: surfaces workspace-scoped commands inside a position-scoped UI. Real-world commands like `_typescript.applyRefactoring` are intended as callbacks for server-issued `Command` payloads with specific arguments — invoking them via the menu with empty args will misbehave silently. The semantic mismatch is unfixable in this option's framing.

**Trade-offs:**
- Accepting that arbitrary commands' returned `workspace/applyEdit` responses won't be collected into a `ProjectTransaction` (the three existing call sites all manage `last_workspace_edits_by_language_server`). For v1, this is acceptable; commands that produce edits will still apply them through the normal `applyEdit` request path.
- Accepting that the v1 implementation passes empty `arguments`. This matches Helix's `:lsp-workspace-command` behaviour cited in the issue.

**Implementation approach:**
1. **`LspStore::execute_command` helper** — `crates/project/src/lsp_store.rs`. Local-branch only for v1 (mirror the local arm of `apply_code_action` at `:5536-5635`, sans the workspace-edit collector). ~40 LOC.
2. **Define the action** — `actions!(lsp, [#[action(name = "Execute")] ExecuteCommand])` in `crates/zed_actions/src/lib.rs` near peers (`:697-704` for `ToggleOutline` shape). ~5 LOC.
3. **New crate `crates/lsp_command_selector/`** — view + `PickerDelegate`, cloned from `crates/language_selector/src/language_selector.rs:22-360`. Delegate snapshots commands from `LocalLspStore::language_servers_for_buffer` (`crates/project/src/lsp_store.rs:1407-1420`) at open time; `confirm` calls the helper from step 1.
4. **Wire `init(cx)`** at the same site that calls `project_symbols::init` (and peers).
5. **Tests** — clone the `execute_command_provider` fixture from `crates/editor/src/editor_tests.rs:17653-17702`; assert (a) picker populates from server-advertised commands, (b) confirm dispatches `ExecuteCommand` with empty `arguments`, (c) empty `execute_command_provider` shows empty picker, (d) optional: commands from multiple servers attached to the same buffer all appear.
6. **Optional keymap default** — entry in `assets/keymaps/default-*.json`.

**Integration points:**
- `crates/project/src/lsp_store.rs` — new public `execute_command` helper alongside existing private call sites at `:2203`, `:3163`, `:5624`.
- `crates/zed_actions/src/lib.rs` — new action definition (peer to `:598-605` `OpenRecent` and `:697-704` `ToggleOutline`).
- `crates/lsp_command_selector/` (new) — modeled on `crates/language_selector/src/language_selector.rs`.
- `crates/zed/src/zed.rs` (or current `project_symbols::init` caller) — one `init(cx)` line.

**Patterns to follow:**
- Picker view + delegate: `crates/language_selector/src/language_selector.rs:22-360` (full template).
- Static action → modal picker registration: `crates/project_symbols/src/project_symbols.rs:20-32` (8-line `init`).
- LSP capability read: `crates/project/src/lsp_store.rs:2170-2176` (capability snapshot).
- `ExecuteCommand` dispatch: `crates/project/src/lsp_store.rs:2202-2211`, `:3163-3171`, `:5624-5631`.
- Test fixture: `crates/editor/src/editor_tests.rs:17653-17702` (`execute_command_provider` + `set_request_handler` + `AtomicUsize` counter).

**Risks:**
- **Returned workspace edits not transactionalised**: v1 helper omits `last_workspace_edits_by_language_server` bookkeeping. **Mitigation**: document the limitation in the helper's doc comment; if needed in v2, refactor the three existing call sites + new one to a shared inner helper that takes a `Option<&mut TransactionCollector>`.
- **Capability mutation between picker-open and confirm** (`lsp_store.rs:12665`, `:13000`): rare; mitigated by snapshotting at open. The confirm path should re-check capability presence and emit a user-visible notification on miss.
- **Collab / remote projects**: v1 gates to local-only. Follow-up should mirror `apply_code_action`'s upstream-client branch (`lsp_store.rs:5537-5557`).
- **Multi-server buffers**: prefix display label with server name (`adapter.name()`) to disambiguate — pattern from existing menu labels like `"debug: "` at `crates/editor/src/code_context_menus.rs:1804-1810`.

## Scope Boundaries

- **In:**
  - Workspace-scoped action `lsp::ExecuteCommand` opening a fuzzy picker over the active buffer's running servers' advertised commands.
  - Confirm dispatches `workspace/executeCommand` with the selected command id and empty `arguments`.
  - Command palette entry (automatic via static action registration).
  - Local-project support.
  - Smoke + integration tests with `FakeLanguageServer`.

- **NOT building:**
  - Argument-prompting UI (the protocol allows commands to accept arguments — v1 always sends `[]`).
  - Collab / remote-project upstream-client proto branch (follow-up).
  - Returned-edit transactional grouping into `ProjectTransaction`.
  - Dynamic per-command palette entries (Option 2 — architecturally blocked).
  - Integration with the code-actions menu (Option 3 — semantic mismatch).
  - Server-provided human-readable labels — the LSP spec doesn't currently provide them; v1 displays the raw command id, optionally prefixed by server name.

## Testing Strategy

**Unit tests:**
- Delegate filters/fuzzy-matches the snapshot of advertised commands (pattern: `crates/language_selector/src/language_selector.rs:611-684`).
- `language_servers_for_buffer` snapshot at open time excludes non-`Running` servers.
- Empty/missing `execute_command_provider` yields an empty picker.

**Integration tests:**
- `FakeLanguageServer` with `execute_command_provider.commands = ["foo"]` (fixture clone of `crates/editor/src/editor_tests.rs:17653-17664`); open picker, confirm "foo", assert `lsp::request::ExecuteCommand` arrives with `command = "foo"`, `arguments = []` (counter pattern `editor_tests.rs:17692-17702`).
- Multi-server buffer (two `register_fake_lsp` calls) — both servers' commands appear, labelled with server name; confirming one dispatches only to that server.

**Manual verification:**
- [ ] With rust-analyzer attached to a `.rs` buffer, `lsp: execute` appears in the command palette.
- [ ] Selecting the entry opens a picker listing rust-analyzer's advertised commands (e.g. `rust-analyzer.runFlycheck`).
- [ ] Confirming a command produces the expected side effect (server log + any visible state change).
- [ ] With no LSP attached, the picker shows an empty state (not a crash, not a missing entry).
- [ ] Optional keymap binding fires the action without going through the palette.

## Open Questions

**Resolved during research:**
- *Are Zed actions registerable at runtime?* — No. `crates/gpui/src/action.rs:282-291` uses `inventory::collect!`, collected once during `ActionRegistry::default()`; `insert_action` is `pub(crate)`; identity is `TypeId`.
- *Can the command palette source entries from a non-action source?* — Yes, via `GlobalCommandPaletteInterceptor` (`crates/command_palette_hooks/src/command_palette_hooks.rs:117-150`), but it's a single global slot owned by vim's `:`-command interceptor at `crates/vim/src/state.rs:785`. Multi-handler support would need a refactor.
- *Is there an existing public `LspStore::execute_command` helper?* — No. The three call sites at `lsp_store.rs:2203`, `:3163`, `:5624` are all private and entangled with surrounding code-action/formatter state.
- *Does the code-actions menu accept non-`textDocument/codeAction` entries?* — Yes (`CodeActionsItem::{Task, DebugScenario}` already non-LSP-sourced), but the semantic scoping is buffer-position, which mismatches workspace commands.

**Requires user input:**
- Should the picker show commands from *all* running servers attached to the buffer, or only the "primary" server? **Default assumption**: all running servers, labelled by server name (matches `code_context_menus.rs:1804-1810` precedent).
- Should there be a default keybinding, or palette-only? **Default assumption**: palette-only for v1 (no keymap collision risk; users can bind one if desired).
- Should v1 send a `WorkspaceConfiguration`/no-args dialog if the server's command expects arguments? **Default assumption**: always empty args for v1 (matches Helix `:lsp-workspace-command`).

**Blockers:**
- None.

## References

- GitHub issue: [zed-industries/zed#13756](https://github.com/zed-industries/zed/issues/13756)
- Existing `executeCommand` call sites: `crates/project/src/lsp_store.rs:2203`, `:3163`, `:5624`
- Capability snapshot pattern: `crates/project/src/lsp_store.rs:2170-2176`, `crates/project/src/lsp_command.rs:2693-2700`
- Action registration internals: `crates/gpui/src/action.rs:282-291`, `crates/gpui_macros/src/register_action.rs:41-43`
- Command palette source: `crates/command_palette/src/command_palette.rs:103-110`
- Picker template (closest fit): `crates/language_selector/src/language_selector.rs:22-360`
- Static-action → modal-picker precedents:
  - `crates/project_symbols/src/project_symbols.rs:20-32`
  - `crates/file_finder/src/file_finder.rs:95-122`
  - `crates/outline/src/outline.rs:23-76`
  - `crates/recent_projects/src/recent_projects.rs:401-450`
- Test fixture template: `crates/editor/src/editor_tests.rs:17653-17702`
