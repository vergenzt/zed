---
date: 2026-05-19T00:34:27-0400
author: tim_vergenz
commit: c3951af24f
branch: main
repository: zed
topic: "Support executing LSP commands (workspace/executeCommand) from the editor UI"
tags: [plan, lsp, command-palette, picker, project, editor]
status: in-review
parent: .rpiv/artifacts/solutions/2026-05-19_00-14-00_lsp-execute-command.md
phase_count: 3
unresolved_phase_count: 0
last_updated: 2026-05-19T00:34:27-0400
last_updated_by: tim_vergenz
---

# LSP `workspace/executeCommand` Picker — Implementation Plan

## Overview

Expose `workspace/executeCommand` to users via a static `lsp::Execute` workspace
action that opens a fuzzy picker over the active buffer's running language
servers' advertised commands. Confirm dispatches the LSP request with empty
arguments. The action surfaces in the command palette automatically through
static action registration; no dynamic palette wiring or GPUI internals are
touched.

## Requirements

- A user can invoke any command listed in `execute_command_provider.commands`
  of a language server attached to the active buffer.
- Discoverable without memorising server-specific command strings (cf.
  Helix's `:lsp-workspace-command`).
- Multi-server buffers: every running server's commands appear, labelled by
  server name.
- Works for local projects in v1.
- A workspace action (Rust type `zed_actions::lsp::ExecuteCommand`,
  registered with action name `"Execute"`, surfaced in the palette as
  `lsp: execute`) registers automatically.
- Confirm dispatches `workspace/executeCommand` with the selected command and
  empty `arguments`.
- Regression test: `FakeLanguageServer`-based assertion that
  `lsp::request::ExecuteCommand` is issued exactly once with the selected
  `command` id.

## Current State Analysis

Zed already drives `workspace/executeCommand` from three private locations,
all coupled to surrounding code-action / formatting state:

- `crates/project/src/lsp_store.rs:2203-2211` — formatter loop inside
  `LocalLspStore::execute_code_action_kind_locally`.
- `crates/project/src/lsp_store.rs:3163-3172` — post-edit command in
  `deserialize_workspace_edit`.
- `crates/project/src/lsp_store.rs:5624-5631` — local branch of
  `LspStore::apply_code_action`.

None is reusable: each is entangled with `last_workspace_edits_by_language_server`
bookkeeping. There is no `pub fn execute_command` on `LspStore`.

### Key Discoveries

- **Public per-buffer running-server snapshot already exists**:
  `LspStore::running_language_servers_for_local_buffer(&self, &Buffer, &mut App)`
  at `crates/project/src/lsp_store.rs:8356-8376` returns running
  `(&Arc<CachedLspAdapter>, &Arc<LanguageServer>)` pairs. No new accessor
  needed — the delegate snapshots from this method.
- **Public single-server lookup**:
  `LspStore::language_server_for_id(LanguageServerId) -> Option<Arc<LanguageServer>>`
  at `crates/project/src/lsp_store.rs:10203-10205` — used at confirm time to
  re-check capability (capabilities mutate at `:12665` / `:13000`).
- **Helper precedent**: `LspStore::apply_code_action` at
  `crates/project/src/lsp_store.rs:5536-5641` — same `&self`, three-arm
  `if upstream / else if local / else` shape the new helper mirrors.
- **Capability-gated buffer lookup idiom**:
  `crates/project/src/lsp_store/inlay_hints.rs:235-302` and
  `crates/project/src/lsp_command.rs:1064-1068` show the canonical
  `let Some(lang_server) = buffer.update(cx, |buf, cx| { self.language_server_for_local_buffer(buf, server_id, cx).map(|(_, s)| s.clone()) }) else { return Task::ready(Ok(default)); };`
  pattern.
- **Picker template**: `crates/language_selector/src/language_selector.rs:1-360`
  is a near-exact structural fit — workspace action → `toggle_modal` →
  `Picker::uniform_list(delegate)` → confirm dispatches a project-level call.
  ~330 lines including tests.
- **Action collected at compile time**:
  `crates/gpui/src/action.rs:282-291` via `inventory::collect!` —
  `lsp::Execute` must be statically declared.
- **Palette auto-discovers static actions**:
  `crates/command_palette/src/command_palette.rs:103-110` enumerates
  registered action names; no extra wiring needed.
- **Test fixture**: `crates/editor/src/editor_tests.rs:17653-17702` shows the
  `execute_command_provider` + `set_request_handler::<lsp::request::ExecuteCommand>`
  + `AtomicUsize` counter pattern verbatim.

## Desired End State

Usage (from a user perspective, after this plan lands):

```text
# Buffer has rust-analyzer attached, which advertises e.g. "rust-analyzer.runFlycheck"
# User opens command palette → types "lsp: execute" → enter
# Picker opens, showing every advertised command labelled by server:
#   rust-analyzer: rust-analyzer.runFlycheck
#   rust-analyzer: rust-analyzer.reloadWorkspace
# User selects one → LSP request dispatched, picker dismisses.
```

Programmatic call shape introduced by this plan:

```rust
lsp_store.update(cx, |lsp_store, cx| {
    lsp_store.execute_command(
        buffer.clone(),
        server_id,
        "rust-analyzer.runFlycheck".to_string(),
        Vec::new(),
        cx,
    )
}).detach_and_log_err(cx);
```

## What We're NOT Doing

- **Argument-prompting UI** — v1 always sends `[]`. Matches Helix's
  `:lsp-workspace-command`.
- **Collab / remote-project proto branch** — the helper returns
  `Task::ready(Err(anyhow!("not supported over collab")))` when
  `upstream_client().is_some()`. A follow-up mirrors `apply_code_action`'s
  upstream branch (`lsp_store.rs:5537-5557`).
- **Returned workspace-edit transactional grouping** — the helper does NOT
  manage `last_workspace_edits_by_language_server`. Commands that produce
  edits still apply them through the normal `applyEdit` request path.
- **Dynamic per-command palette entries** — architecturally blocked by
  `inventory`-based static action registration.
- **Code-actions menu integration** — semantic mismatch (workspace-scoped vs
  position-scoped); rejected in solutions Option 3.
- **Server-provided human-readable labels** — the LSP spec doesn't provide
  them. Display the raw command id, server-prefixed.
- **Default keybinding** — palette-only for v1; users can bind one.

## Decisions

### Action namespace and name

**Decision**: `actions!(lsp, [#[action(name = "Execute")] ExecuteCommand])`
defined in `crates/zed_actions/src/lib.rs` under a new `pub mod lsp` block,
mirroring the existing `pub mod outline` at `crates/zed_actions/src/lib.rs:697-704`.

Evidence: peer pattern at `crates/zed_actions/src/lib.rs:697-704`:
```rust
pub mod outline {
    actions!(outline, [#[action(name = "Toggle")] ToggleOutline]);
}
```

Surfaces in the palette as `lsp: execute`.

### `LspStore::execute_command` shape

**Decision**: `&self`, three-arm dispatch; collab returns `Err`; missing
server returns `Ok(None)`; happy path returns `Ok(Some(value))` from the
server. Modelled on `apply_code_action` at `lsp_store.rs:5536-5641` and the
single-server pattern in `resolve_inlay_hint` at
`lsp_store/inlay_hints.rs:235-302`.

### Per-buffer server snapshot

**Decision**: Reuse existing public
`LspStore::running_language_servers_for_local_buffer` at
`lsp_store.rs:8356-8376`. No new accessor.

### Picker crate location

**Ambiguity**: Solutions doc offered "new crate `crates/lsp_command_selector/`
or housed in `crates/language_tools/`".

**Explored**:
- **A. New crate `crates/lsp_command_selector`** — matches the four picker
  precedents (`language_selector`, `project_symbols`, `outline`,
  `recent_projects`), each a top-level crate. Adds ~5 lines to root
  `Cargo.toml` + new `Cargo.toml`.
- **B. Module inside `crates/language_tools`** — fewer new files, but breaks
  the modal-picker convention used by all four siblings; adds an unrelated
  dependency edge on `picker` to `language_tools`.

**Decision**: **A — new crate `crates/lsp_command_selector`**. Developer
confirmed at design checkpoint.

### Label format

**Decision**: Always `"{server-name}: {command-id}"`, single- and multi-server
cases alike. No conditional logic. Pattern from
`crates/editor/src/code_context_menus.rs:1804-1810` (`"debug: "` prefix).

### Empty-state behaviour

**Decision**: Open the modal regardless; picker shows zero matches when no
server / no buffer / no advertised commands. Matches `language_selector`
behaviour (modal opens even with no registered languages).

### Collab behaviour

**Decision**: Picker registers unconditionally. The `LspStore::execute_command`
helper returns `Task::ready(Err(anyhow!("execute_command is not supported over collab")))`
when `upstream_client().is_some()`. Picker confirm path surfaces the error
via `workspace::Workspace::show_error`.

### Capability re-check at confirm

**Decision**: Re-fetch the server via `LspStore::language_server_for_id` at
confirm time and verify the command is still in
`capabilities().execute_command_provider.commands`. On miss, surface a
notification and dismiss. Defends against the capability mutation at
`lsp_store.rs:12665` / `:13000` between picker-open and confirm.

### Arguments

**Decision**: Always `Vec::new()` for v1. Matches Helix
`:lsp-workspace-command` and v1 scope.

## Phase 1: Action + LspStore::execute_command helper

### Overview

Foundation phase: declares the `lsp::Execute` action in `zed_actions` and
adds the `pub fn execute_command` helper on `LspStore` that the picker will
call. No UI yet. Depends on nothing; must complete before Phase 2 and 3.

### Changes Required:

#### 1. crates/zed_actions/src/lib.rs

**File**: crates/zed_actions/src/lib.rs
**Changes**: MODIFY — add a `pub mod lsp` block declaring the `Execute`
action, mirroring `pub mod outline` at `:697-704`. Insert immediately after
the closing `}` of `pub mod outline { ... }` (line 707), before the next
`actions!(zed_predict_onboarding, ...)` block.

```rust
pub mod lsp {
    use gpui::actions;

    actions!(
        lsp,
        [
            /// Opens the workspace/executeCommand picker over the active
            /// buffer's running language servers' advertised commands.
            #[action(name = "Execute")]
            ExecuteCommand
        ]
    );
}
```

#### 2. crates/project/src/lsp_store.rs

**File**: crates/project/src/lsp_store.rs
**Changes**: MODIFY — add `pub fn execute_command(&self, buffer, server_id,
command, arguments, cx) -> Task<Result<Option<serde_json::Value>>>` on
`impl LspStore`. Insert immediately after the closing `}` of
`apply_code_action` (`:5647`), before `pub fn apply_code_action_kind` at
`:5649`. All used symbols (`anyhow!`, `Result`, `Context`, `lsp`,
`serde_json::Value`, `Task`, `ProjectSettings`) are already imported at
the top of the file (`:54`, `:91`, `:111`).

```rust
    pub fn execute_command(
        &self,
        buffer: Entity<Buffer>,
        server_id: LanguageServerId,
        command: String,
        arguments: Vec<serde_json::Value>,
        cx: &mut Context<Self>,
    ) -> Task<Result<Option<serde_json::Value>>> {
        if self.upstream_client().is_some() {
            return Task::ready(Err(anyhow!(
                "lsp execute_command is not supported over collab"
            )));
        }
        if !self.mode.is_local() {
            return Task::ready(Err(anyhow!(
                "lsp execute_command requires a local project"
            )));
        }
        let Some(lang_server) = buffer.update(cx, |buffer, cx| {
            self.language_server_for_local_buffer(buffer, server_id, cx)
                .map(|(_, server)| server.clone())
        }) else {
            return Task::ready(Ok(None));
        };
        let command_is_advertised = lang_server
            .capabilities()
            .execute_command_provider
            .as_ref()
            .is_some_and(|opts| opts.commands.iter().any(|c| c == &command));
        if !command_is_advertised {
            return Task::ready(Err(anyhow!(
                "language server {} no longer advertises command {}",
                lang_server.name(),
                command
            )));
        }
        let request_timeout = ProjectSettings::get_global(cx)
            .global_lsp_settings
            .get_request_timeout();
        cx.spawn(async move |_, _| {
            let response = lang_server
                .request::<lsp::request::ExecuteCommand>(
                    lsp::ExecuteCommandParams {
                        command,
                        arguments,
                        ..lsp::ExecuteCommandParams::default()
                    },
                    request_timeout,
                )
                .await
                .into_response()
                .context("workspace/executeCommand request")?;
            Ok(response)
        })
    }
```

### Success Criteria:

#### Automated Verification:
- [x] `zed_actions` builds: `cargo build -p zed_actions`
- [x] `project` builds: `cargo build -p project`
- [x] Action registers: `cargo run -p zed_actions --example dump_actions 2>/dev/null | grep -i 'lsp::Execute'` (or equivalent—if no example exists, grep the generated registry source). Otherwise fall back to: `grep -r 'lsp::ExecuteCommand\|namespace = lsp' crates/zed_actions/src/lib.rs` returns at least one hit.
- [x] No new clippy warnings in touched crates: `./script/clippy -p zed_actions -p project`

#### Manual Verification:
- [x] `pub fn execute_command` is reachable from outside `crates/project` (i.e. callable as `lsp_store.execute_command(...)` from another crate) — confirmed by Phase 2 compiling against it.

## Phase 2: `lsp_command_selector` crate — picker view + delegate + tests

### Overview

Creates the new crate with the modal view, picker delegate, and integration
tests. Self-contained: tests call `super::init(cx)` directly. Depends on
Phase 1 (uses the `lsp::Execute` action and `LspStore::execute_command`
helper). Cannot run in parallel with Phase 1.

### Changes Required:

#### 1. crates/lsp_command_selector/Cargo.toml

**File**: crates/lsp_command_selector/Cargo.toml
**Changes**: NEW — crate manifest, modelled on
`crates/language_selector/Cargo.toml`.

```toml
[package]
name = "lsp_command_selector"
version = "0.1.0"
edition.workspace = true
publish.workspace = true
license = "GPL-3.0-or-later"

[lints]
workspace = true

[lib]
path = "src/lsp_command_selector.rs"
doctest = false

[dependencies]
anyhow.workspace = true
editor.workspace = true
fuzzy.workspace = true
gpui.workspace = true
language.workspace = true
lsp.workspace = true
picker.workspace = true
project.workspace = true
ui.workspace = true
util.workspace = true
workspace.workspace = true
zed_actions.workspace = true

[dev-dependencies]
editor = { workspace = true, features = ["test-support"] }
gpui = { workspace = true, features = ["test-support"] }
language = { workspace = true, features = ["test-support"] }
lsp = { workspace = true, features = ["test-support"] }
project = { workspace = true, features = ["test-support"] }
serde_json.workspace = true
settings = { workspace = true, features = ["test-support"] }
workspace = { workspace = true, features = ["test-support"] }
```

#### 2. crates/lsp_command_selector/src/lsp_command_selector.rs

**File**: crates/lsp_command_selector/src/lsp_command_selector.rs
**Changes**: NEW — `LspCommandSelector` view + `LspCommandSelectorDelegate`
+ integration tests with `FakeLanguageServer`. Modelled on
`crates/language_selector/src/language_selector.rs:1-360` for the view shape
and `crates/editor/src/editor_tests.rs:17653-17702` for the test fixture.

```rust
use anyhow::anyhow;
use editor::Editor;
use fuzzy::{StringMatch, StringMatchCandidate, match_strings};
use gpui::{
    App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, ParentElement,
    Render, Styled, WeakEntity, Window, rems,
};
use language::Buffer;
use lsp::LanguageServerId;
use picker::{Picker, PickerDelegate};
use project::Project;
use std::sync::Arc;
use ui::{HighlightedLabel, ListItem, ListItemSpacing, prelude::*};
use util::ResultExt;
use workspace::{ModalView, Workspace};
use zed_actions::lsp::ExecuteCommand;

pub fn init(cx: &mut App) {
    cx.observe_new(LspCommandSelector::register).detach();
}

pub struct LspCommandSelector {
    picker: Entity<Picker<LspCommandSelectorDelegate>>,
}

impl LspCommandSelector {
    fn register(
        workspace: &mut Workspace,
        _window: Option<&mut Window>,
        _: &mut Context<Workspace>,
    ) {
        workspace.register_action(|workspace, _: &ExecuteCommand, window, cx| {
            Self::toggle(workspace, window, cx);
        });
    }

    fn toggle(
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Option<()> {
        let buffer = workspace
            .active_item(cx)?
            .act_as::<Editor>(cx)?
            .read(cx)
            .active_buffer(cx)?;
        let project = workspace.project().clone();
        let weak_workspace = cx.entity().downgrade();
        let candidates = collect_candidates(&project, &buffer, cx);

        workspace.toggle_modal(window, cx, move |window, cx| {
            LspCommandSelector::new(weak_workspace, buffer, project, candidates, window, cx)
        });
        Some(())
    }

    fn new(
        workspace: WeakEntity<Workspace>,
        buffer: Entity<Buffer>,
        project: Entity<Project>,
        candidates: Vec<LspCommandCandidate>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let delegate = LspCommandSelectorDelegate::new(
            cx.entity().downgrade(),
            workspace,
            buffer,
            project,
            candidates,
        );
        let picker = cx.new(|cx| Picker::uniform_list(delegate, window, cx));
        Self { picker }
    }
}

impl Render for LspCommandSelector {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .key_context("LspCommandSelector")
            .w(rems(34.))
            .child(self.picker.clone())
    }
}

impl Focusable for LspCommandSelector {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.picker.focus_handle(cx)
    }
}

impl EventEmitter<DismissEvent> for LspCommandSelector {}
impl ModalView for LspCommandSelector {}

#[derive(Clone, Debug)]
pub struct LspCommandCandidate {
    pub server_id: LanguageServerId,
    pub server_name: Arc<str>,
    pub command: Arc<str>,
    pub label: String,
}

fn collect_candidates(
    project: &Entity<Project>,
    buffer: &Entity<Buffer>,
    cx: &mut App,
) -> Vec<LspCommandCandidate> {
    let lsp_store = project.read(cx).lsp_store().clone();
    lsp_store.update(cx, |lsp_store, cx| {
        buffer.update(cx, |buffer, cx| {
            lsp_store
                .running_language_servers_for_local_buffer(buffer, cx)
                .flat_map(|(_, server)| {
                    let server_id = server.server_id();
                    let server_name: Arc<str> = server.name().as_ref().into();
                    let commands = server
                        .capabilities()
                        .execute_command_provider
                        .as_ref()
                        .map(|opts| opts.commands.clone())
                        .unwrap_or_default();
                    commands
                        .into_iter()
                        .map({
                            let server_name = server_name.clone();
                            move |command| LspCommandCandidate {
                                server_id,
                                server_name: server_name.clone(),
                                label: format!("{server_name}: {command}"),
                                command: Arc::from(command.as_str()),
                            }
                        })
                        .collect::<Vec<_>>()
                })
                .collect()
        })
    })
}

pub struct LspCommandSelectorDelegate {
    selector: WeakEntity<LspCommandSelector>,
    workspace: WeakEntity<Workspace>,
    buffer: Entity<Buffer>,
    project: Entity<Project>,
    candidates: Vec<LspCommandCandidate>,
    match_candidates: Vec<StringMatchCandidate>,
    matches: Vec<StringMatch>,
    selected_index: usize,
}

impl LspCommandSelectorDelegate {
    fn new(
        selector: WeakEntity<LspCommandSelector>,
        workspace: WeakEntity<Workspace>,
        buffer: Entity<Buffer>,
        project: Entity<Project>,
        candidates: Vec<LspCommandCandidate>,
    ) -> Self {
        let match_candidates = candidates
            .iter()
            .enumerate()
            .map(|(ix, c)| StringMatchCandidate::new(ix, &c.label))
            .collect();
        Self {
            selector,
            workspace,
            buffer,
            project,
            candidates,
            match_candidates,
            matches: Vec::new(),
            selected_index: 0,
        }
    }
}

impl PickerDelegate for LspCommandSelectorDelegate {
    type ListItem = ListItem;

    fn placeholder_text(&self, _window: &mut Window, _cx: &mut App) -> Arc<str> {
        "Execute LSP command…".into()
    }

    fn match_count(&self) -> usize {
        self.matches.len()
    }

    fn selected_index(&self) -> usize {
        self.selected_index
    }

    fn set_selected_index(
        &mut self,
        ix: usize,
        _window: &mut Window,
        _cx: &mut Context<Picker<Self>>,
    ) {
        self.selected_index = ix;
    }

    fn update_matches(
        &mut self,
        query: String,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> gpui::Task<()> {
        let background = cx.background_executor().clone();
        let match_candidates = self.match_candidates.clone();
        let query_is_empty = query.is_empty();
        cx.spawn_in(window, async move |this, cx| {
            let matches = if query_is_empty {
                match_candidates
                    .into_iter()
                    .enumerate()
                    .map(|(ix, c)| StringMatch {
                        candidate_id: ix,
                        string: c.string,
                        positions: Vec::new(),
                        score: 0.0,
                    })
                    .collect()
            } else {
                match_strings(
                    &match_candidates,
                    &query,
                    false,
                    true,
                    100,
                    &Default::default(),
                    background,
                )
                .await
            };
            this.update_in(cx, |this, _window, cx| {
                this.delegate.matches = matches;
                this.delegate.selected_index = 0;
                cx.notify();
            })
            .log_err();
        })
    }

    fn confirm(&mut self, _: bool, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        let Some(mat) = self.matches.get(self.selected_index) else {
            self.dismissed(window, cx);
            return;
        };
        let Some(candidate) = self.candidates.get(mat.candidate_id).cloned() else {
            self.dismissed(window, cx);
            return;
        };
        let buffer = self.buffer.clone();
        let workspace = self.workspace.clone();
        let lsp_store = self.project.read(cx).lsp_store().clone();

        let task = lsp_store.update(cx, |lsp_store, cx| {
            let still_advertised = lsp_store
                .language_server_for_id(candidate.server_id)
                .and_then(|server| {
                    server
                        .capabilities()
                        .execute_command_provider
                        .as_ref()
                        .map(|opts| {
                            opts.commands
                                .iter()
                                .any(|c| c.as_str() == candidate.command.as_ref())
                        })
                })
                .unwrap_or(false);
            if !still_advertised {
                return None;
            }
            Some(lsp_store.execute_command(
                buffer,
                candidate.server_id,
                candidate.command.as_ref().to_string(),
                Vec::new(),
                cx,
            ))
        });

        if let Some(task) = task {
            let workspace_for_err = workspace.clone();
            cx.spawn_in(window, async move |_, cx| {
                if let Err(err) = task.await {
                    workspace_for_err
                        .update(cx, |workspace, cx| workspace.show_error(&err, cx))
                        .log_err();
                }
            })
            .detach();
        } else {
            workspace
                .update(cx, |workspace, cx| {
                    workspace.show_error(
                        &anyhow!(
                            "language server {} no longer advertises command {}",
                            candidate.server_name,
                            candidate.command,
                        ),
                        cx,
                    );
                })
                .log_err();
        }
        self.dismissed(window, cx);
    }

    fn dismissed(&mut self, _: &mut Window, cx: &mut Context<Picker<Self>>) {
        self.selector
            .update(cx, |_, cx| cx.emit(DismissEvent))
            .log_err();
    }

    fn render_match(
        &self,
        ix: usize,
        selected: bool,
        _: &mut Window,
        _cx: &mut Context<Picker<Self>>,
    ) -> Option<Self::ListItem> {
        let mat = self.matches.get(ix)?;
        let candidate = self.candidates.get(mat.candidate_id)?;
        Some(
            ListItem::new(ix)
                .inset(true)
                .spacing(ListItemSpacing::Sparse)
                .toggle_state(selected)
                .child(HighlightedLabel::new(
                    candidate.label.clone(),
                    mat.positions.clone(),
                )),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, VisualTestContext};
    use language::{FakeLspAdapter, Language, LanguageConfig, LanguageMatcher};
    use lsp::ServerCapabilities;
    use project::{Project, ProjectPath};
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use util::{path, rel_path::rel_path};
    use workspace::{AppState, MultiWorkspace};

    fn init_test(cx: &mut TestAppContext) -> Arc<AppState> {
        cx.update(|cx| {
            let app_state = AppState::test(cx);
            settings::init(cx);
            editor::init(cx);
            super::init(cx);
            app_state
        })
    }

    fn rust_language() -> Arc<Language> {
        Arc::new(Language::new(
            LanguageConfig {
                name: "Rust".into(),
                matcher: LanguageMatcher {
                    path_suffixes: vec!["rs".into()],
                    ..Default::default()
                },
                ..Default::default()
            },
            None,
        ))
    }

    async fn open_buffer(
        workspace: &Entity<Workspace>,
        project: &Entity<Project>,
        file_path: &str,
        cx: &mut VisualTestContext,
    ) -> Entity<Editor> {
        let worktree_id = project.update(cx, |project, cx| {
            project
                .worktrees(cx)
                .next()
                .expect("worktree")
                .read(cx)
                .id()
        });
        let project_path = ProjectPath {
            worktree_id,
            path: rel_path(file_path).into(),
        };
        let item = workspace
            .update_in(cx, |workspace, window, cx| {
                workspace.open_path(project_path, None, true, window, cx)
            })
            .await
            .expect("file opens");
        cx.update(|_, cx| item.act_as::<Editor>(cx).expect("editor"))
    }

    fn active_picker(
        workspace: &Entity<Workspace>,
        cx: &mut VisualTestContext,
    ) -> Entity<Picker<LspCommandSelectorDelegate>> {
        workspace.update(cx, |w, cx| {
            w.active_modal::<LspCommandSelector>(cx)
                .expect("modal should be open")
                .read(cx)
                .picker
                .clone()
        })
    }

    #[gpui::test]
    async fn test_picker_lists_advertised_commands_and_confirm_dispatches(
        cx: &mut TestAppContext,
    ) {
        let app_state = init_test(cx);
        app_state
            .fs
            .as_fake()
            .insert_tree(path!("/a"), json!({ "main.rs": "fn main() {}\n" }))
            .await;
        let project = Project::test(app_state.fs.clone(), [path!("/a").as_ref()], cx).await;
        let registry = project.read_with(cx, |p, _| p.languages().clone());
        registry.add(rust_language());
        let call_count = Arc::new(AtomicUsize::new(0));
        let _servers = registry.register_fake_lsp(
            "Rust",
            FakeLspAdapter {
                capabilities: ServerCapabilities {
                    execute_command_provider: Some(lsp::ExecuteCommandOptions {
                        commands: vec!["the.command".into()],
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                initializer: Some(Box::new({
                    let call_count = call_count.clone();
                    move |fake| {
                        fake.set_request_handler::<lsp::request::ExecuteCommand, _, _>({
                            let call_count = call_count.clone();
                            move |params, _| {
                                assert_eq!(params.command, "the.command");
                                let call_count = call_count.clone();
                                async move {
                                    call_count.fetch_add(1, Ordering::Release);
                                    Ok(Some(json!(null)))
                                }
                            }
                        });
                    }
                })),
                ..Default::default()
            },
        );

        let window =
            cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
        let workspace = window
            .read_with(cx, |mw, _| mw.workspace().clone())
            .unwrap();
        let cx = &mut VisualTestContext::from_window(*window, cx);
        let _editor = open_buffer(&workspace, &project, "main.rs", cx).await;
        cx.run_until_parked();

        cx.dispatch_action(ExecuteCommand);
        cx.run_until_parked();

        let picker = active_picker(&workspace, cx);
        picker.read_with(cx, |p, _| {
            assert_eq!(p.delegate.candidates.len(), 1);
            assert_eq!(p.delegate.candidates[0].command.as_ref(), "the.command");
            assert!(
                p.delegate.candidates[0].label.contains(": the.command"),
                "label should be server-prefixed, got {:?}",
                p.delegate.candidates[0].label,
            );
            assert_eq!(p.delegate.matches.len(), 1);
        });

        picker.update_in(cx, |p, window, cx| p.delegate.confirm(false, window, cx));
        cx.run_until_parked();

        assert_eq!(
            call_count.load(Ordering::Acquire),
            1,
            "workspace/executeCommand should be dispatched exactly once"
        );
    }

    #[gpui::test]
    async fn test_picker_is_empty_when_no_execute_command_capability(cx: &mut TestAppContext) {
        let app_state = init_test(cx);
        app_state
            .fs
            .as_fake()
            .insert_tree(path!("/a"), json!({ "main.rs": "fn main() {}\n" }))
            .await;
        let project = Project::test(app_state.fs.clone(), [path!("/a").as_ref()], cx).await;
        let registry = project.read_with(cx, |p, _| p.languages().clone());
        registry.add(rust_language());
        let _servers = registry.register_fake_lsp(
            "Rust",
            FakeLspAdapter {
                capabilities: ServerCapabilities::default(),
                ..Default::default()
            },
        );

        let window =
            cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
        let workspace = window
            .read_with(cx, |mw, _| mw.workspace().clone())
            .unwrap();
        let cx = &mut VisualTestContext::from_window(*window, cx);
        let _editor = open_buffer(&workspace, &project, "main.rs", cx).await;
        cx.run_until_parked();

        cx.dispatch_action(ExecuteCommand);
        cx.run_until_parked();

        let picker = active_picker(&workspace, cx);
        picker.read_with(cx, |p, _| {
            assert!(
                p.delegate.candidates.is_empty(),
                "no advertised commands should yield no candidates"
            );
            assert_eq!(p.delegate.matches.len(), 0);
        });
    }
}
```

#### 3. Cargo.toml

**File**: Cargo.toml
**Changes**: MODIFY — add `"crates/lsp_command_selector"` to `[workspace] members`
(after `"crates/lsp",` at line 130) and add the path entry under
`[workspace.dependencies]` (after `lsp = { path = "crates/lsp" }` at line 388).

```toml
# In [workspace] members, after "crates/lsp",:
    "crates/lsp_command_selector",

# In [workspace.dependencies], after `lsp = { path = "crates/lsp" }`:
lsp_command_selector = { path = "crates/lsp_command_selector" }
```

### Success Criteria:

#### Automated Verification:
- [x] Crate builds: `cargo build -p lsp_command_selector`
- [x] Tests pass: `cargo test -p lsp_command_selector`
- [x] Workspace still resolves with the new member: `cargo metadata --no-deps --format-version 1 | grep -q '"name":"lsp_command_selector"'`
- [x] No new clippy warnings: `./script/clippy -p lsp_command_selector`

#### Manual Verification:
- [ ] In a buffer with a real LSP that advertises `execute_command_provider.commands` (e.g. rust-analyzer), dispatching `lsp::Execute` from the command palette opens the picker with that server's commands listed and prefixed by the server name.
- [ ] Selecting a command produces the expected side effect from the language server (visible via server logs, or `RUST_LOG=info` zed run).
- [ ] In a buffer with no LSP attached, the modal opens with zero entries (no crash).

## Phase 3: Wire init into the app

### Overview

Calls `lsp_command_selector::init(cx)` in `crates/zed/src/main.rs` next to
peers (`outline::init`, `project_symbols::init`, `language_selector::init`).
Depends on Phase 2. Cannot run in parallel.

### Changes Required:

#### 1. crates/zed/Cargo.toml

**File**: crates/zed/Cargo.toml
**Changes**: MODIFY — add `lsp_command_selector.workspace = true` to the
`[dependencies]` section, between `log.workspace = true` (line 151) and
`markdown.workspace = true` (line 152) to keep alphabetical order.

```toml
log.workspace = true
lsp_command_selector.workspace = true
markdown.workspace = true
```

#### 2. crates/zed/src/main.rs

**File**: crates/zed/src/main.rs
**Changes**: MODIFY — add `lsp_command_selector::init(cx);` immediately
after `language_selector::init(cx);` at `:763`, before
`line_ending_selector::init(cx);` at `:764`. Keeps the modal-selector init
group contiguous.

```rust
        language_selector::init(cx);
        lsp_command_selector::init(cx);
        line_ending_selector::init(cx);
```

### Success Criteria:

#### Automated Verification:
- [ ] Zed binary builds: `cargo build -p zed` — _blocked locally by missing Metal toolchain (pre-existing env issue, unrelated to this change)_
- [ ] No new clippy warnings: `./script/clippy -p zed` — _blocked by the same Metal toolchain issue_
- [x] `lsp_command_selector::init` is wired exactly once: `grep -c 'lsp_command_selector::init' crates/zed/src/main.rs` returns `1`
- [x] Action surfaces in registered actions (sanity grep): `grep -q 'lsp_command_selector' crates/zed/Cargo.toml`

#### Manual Verification:
- [ ] Start the editor with a real LSP attached (e.g. open a `.rs` file with rust-analyzer installed); command palette (cmd-shift-p) shows `lsp: execute`.
- [ ] Selecting it opens the picker with rust-analyzer's advertised commands.
- [ ] Confirming one produces the expected server-side side effect.
- [ ] With no LSP attached, the palette entry still appears and selecting it opens an empty modal (no crash).

## Ordering Constraints

- Phase 1 must complete before Phase 2 (Phase 2's delegate imports the
  `zed_actions::lsp::Execute` action and calls `LspStore::execute_command`).
- Phase 2 must complete before Phase 3 (Phase 3 calls
  `lsp_command_selector::init`, which only exists after Phase 2).
- No phases can run in parallel — strict sequential dependency chain.

## Verification Notes

- **Action namespace lives only in `zed_actions`** — duplicating it in the
  new crate would create two `TypeId`s for the same logical action. Phase 2
  imports `zed_actions::lsp::Execute`.
- **Capability mutation between open and confirm** — Phase 2's confirm path
  must re-check `execute_command_provider.commands` via
  `LspStore::language_server_for_id`, not the snapshot taken at open.
- **`as_local()` returns `None` over collab** — `running_language_servers_for_local_buffer`
  yields an empty iterator under collab; the picker will open empty, which
  matches the empty-state decision. No additional gating needed in Phase 2.
- **Workspace activate flow** — modal must be registered via
  `workspace.register_action(|workspace, _: &ExecuteCommand, window, cx| ...)` then
  `workspace.toggle_modal(window, cx, |window, cx| ...)`. Pattern at
  `language_selector.rs:42-65`.
- **Test pattern**: cloning the `editor_tests.rs:17653-17702` fixture is the
  shortest path. Use `AtomicUsize` counter on the request handler to assert
  exactly-once dispatch.
- **No clippy regressions**: project standard is `./script/clippy` per
  AGENTS.md.

## Performance Considerations

- Picker snapshots all running servers' advertised commands at open time.
  Server count per buffer is typically 1–3; advertised command count is
  typically <30. Fuzzy match over <100 strings is trivial.
- Capability re-check at confirm is one method call — negligible.

## Migration Notes

Not applicable — no persisted schema changes, no existing user-facing
behaviour modified.

## Pattern References

- `crates/language_selector/src/language_selector.rs:22-360` — picker view +
  delegate template (closest structural fit).
- `crates/project_symbols/src/project_symbols.rs:20-32` — concise
  `init(cx)` body via `workspace.toggle_modal`.
- `crates/zed_actions/src/lib.rs:697-704` — `pub mod outline { actions!(...) }`
  pattern for the new `pub mod lsp`.
- `crates/project/src/lsp_store.rs:5536-5641` — `apply_code_action` shape
  for the new `execute_command` helper.
- `crates/project/src/lsp_store/inlay_hints.rs:235-302` — single-server
  `(buffer, server_id) -> Task<Result<...>>` shape.
- `crates/editor/src/editor_tests.rs:17653-17702` — `FakeLanguageServer`
  fixture with `execute_command_provider` + `set_request_handler` +
  `AtomicUsize` counter.

## Developer Context

### Step 5 — Design checkpoint (4 questions, batched)

- **Q: Where should the new picker crate live?** Options: (A) new crate
  `crates/lsp_command_selector`, (B) inside `crates/language_tools`.
  Evidence: four picker precedents at `crates/language_selector/`,
  `crates/project_symbols/`, `crates/outline/`, `crates/recent_projects/`
  all live as top-level crates.
  **A — new crate**.
- **Q: Multi-server label style.** Options: (A) always prefix with server
  name, (B) prefix only when 2+ servers attached. Evidence: `"debug: "`
  prefix pattern at `crates/editor/src/code_context_menus.rs:1804-1810`.
  **A — always prefix**.
- **Q: Empty-state behaviour.** Options: (A) open modal with empty list,
  (B) show notification and don't open modal. Evidence: `language_selector`
  modal opens even with no registered languages.
  **A — open empty modal**.
- **Q: Collab / remote v1 behaviour.** Options: (A) `execute_command`
  returns `Err`, picker confirm surfaces notification; (B) hide the action
  via `CommandPaletteFilter`. Evidence: solutions doc default + simpler
  filter-free init path.
  **A — return error + notification**.

## Plan History

- Phase 1: Action + LspStore::execute_command helper — approved as generated
- Phase 2: lsp_command_selector crate — approved as generated
- Phase 3: Wire init into the app — approved as generated

## Plan Review (Step 10)

_Independent post-finalization review by artifact-reviewer subagent. Findings triaged at Step 11._

| plan-loc | codebase-loc | severity | dimension | finding | recommendation | resolution |
| --- | --- | --- | --- | --- | --- | --- |
| Verification Notes (workspace activate flow bullet) | <n/a> | suggestion | actionability | Verification Notes prose says `workspace.register_action(\|workspace, _: &Execute, …\|)` but Phase 1 declares the type as `ExecuteCommand` and Phase 2 imports/registers `&ExecuteCommand` — the prose snippet is internally inconsistent and an implementer copy-pasting it would not compile | Change the verification-notes snippet to `&ExecuteCommand` to match the type defined in Phase 1 §1 and used in Phase 2 §2 | applied: fixed Verification Notes snippet to `&ExecuteCommand` |
| Phase 2 §2 (lsp_command_selector.rs) | crates/lsp/src/lsp.rs:1338 | concern | code-quality | `collect_candidates` calls `server.capabilities()` which clones the full `ServerCapabilities` for each server just to read `execute_command_provider.commands`; the same happens in `confirm`'s re-check via `language_server_for_id` | Bind the clone once into a local (`let caps = server.capabilities();`) so the temporary's borrow lifetime is explicit and the clone is not repeated in tight code paths | _pending_ |
| Phase 2 §2 (lsp_command_selector.rs) | crates/picker/src/picker.rs:67 | concern | code-quality | `confirm` calls `self.dismissed(window, cx)` synchronously after spawning the request task; the success path silently discards the `Ok(Some(value))` response from the LSP server | Either log the response on success in the spawned task or document explicitly that the response payload is intentionally discarded for v1 | _pending_ |
| Phase 2 §2 (lsp_command_selector.rs) | crates/project/src/lsp_store.rs:8356 | concern | codebase-fit | The chained `lsp_store.update(cx, \|lsp_store, cx\| buffer.update(cx, \|buffer, cx\| …))` reborrows `cx` twice inside an `&mut LspStore` capture — more constrained than the `language_selector` precedent and may surprise the borrow checker | Flatten by capturing the iterator's output into a `Vec<(LanguageServerId, Arc<str>, Vec<String>)>` inside the inner `buffer.update`, then build the `LspCommandCandidate`s after the nested updates close | _pending_ |
| Phase 2 §2 (lsp_command_selector.rs, tests) | crates/language_selector/src/language_selector.rs:343 | concern | codebase-fit | `init_test` orders calls `AppState::test(cx); settings::init(cx); editor::init(cx); super::init(cx)`, but the established sibling order in `language_selector` is `AppState::test; settings::init; super::init; editor::init` | Reorder to match the `language_selector` precedent: `settings::init` → `super::init` → `editor::init` | _pending_ |
| Phase 2 §2 (lsp_command_selector.rs, tests) | <n/a> | concern | actionability | The first test asserts `call_count == 1` after `picker.update_in(cx, \|p, w, cx\| p.delegate.confirm(false, w, cx))` then `cx.run_until_parked()`, but `confirm` immediately dismisses the modal; the test cannot distinguish "dispatched" from "dispatched-but-errored" | Add an assertion that the awaited task returned `Ok` (e.g. via a second flag set inside the handler) and verify the test still passes after the modal is dismissed | _pending_ |
| Phase 2 §1 (Cargo.toml) | crates/zed_actions/Cargo.toml | concern | codebase-fit | `serde_json.workspace = true` appears under `[dev-dependencies]` but the runtime code uses `serde_json::Value` indirectly via `lsp_store.execute_command`'s arguments param — runtime path only constructs `Vec::new()` so no `serde_json` runtime dep is strictly required for v1 | Confirm `serde_json` placement is correct (dev-only is fine for v1); no code change needed if the v1 scope holds | _pending_ |
| Phase 1 §2 (lsp_store.rs) | crates/project/src/lsp_store.rs:5536 | suggestion | code-quality | `execute_command` re-checks `execute_command_provider.commands` before dispatch and returns `Err` on miss, but the existing `apply_code_action` precedent at `:5605-5612` *logs and returns `Ok(default)`* in the same condition — divergent error semantics for the same "server dropped capability" race | Either align with the precedent (log + `Ok(None)`) or document why the picker path warrants a hard error so a reviewer doesn't change it back | _pending_ |
| Phase 1 §2 (lsp_store.rs) | crates/project/src/lsp_store.rs:48 | suggestion | codebase-fit | The helper grabs `request_timeout` outside the `buffer.update` block via `ProjectSettings::get_global(cx)`, whereas `apply_code_action` fetches it *inside* `buffer.update` (`:5564`) | Move the `request_timeout` fetch inside the `buffer.update` closure to match `apply_code_action`'s shape | _pending_ |

## References

- Solutions artifact: `.rpiv/artifacts/solutions/2026-05-19_00-14-00_lsp-execute-command.md`
- GitHub issue: [zed-industries/zed#13756](https://github.com/zed-industries/zed/issues/13756)
- Existing `executeCommand` call sites: `crates/project/src/lsp_store.rs:2203`, `:3163`, `:5624`
- Picker template: `crates/language_selector/src/language_selector.rs`
- Action precedent: `crates/zed_actions/src/lib.rs:697-704` (`pub mod outline`)
- Helper precedent: `crates/project/src/lsp_store.rs:5536-5641` (`apply_code_action`)
- Public per-buffer server accessor: `crates/project/src/lsp_store.rs:8356-8376`
- Test fixture: `crates/editor/src/editor_tests.rs:17653-17702`
