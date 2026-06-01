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
    let lsp_store = project.read(cx).lsp_store();
    lsp_store.update(cx, |lsp_store, cx| {
        let raw: Vec<(LanguageServerId, Arc<str>, Vec<String>)> =
            buffer.update(cx, |buffer, cx| {
                lsp_store
                    .running_language_servers_for_local_buffer(buffer, cx)
                    .map(|(_, server)| {
                        let server_id = server.server_id();
                        let server_name: Arc<str> =
                            server.name().0.as_ref().to_string().into();
                        let capabilities = server.capabilities();
                        let commands = capabilities
                            .execute_command_provider
                            .as_ref()
                            .map(|opts| opts.commands.clone())
                            .unwrap_or_default();
                        (server_id, server_name, commands)
                    })
                    .collect()
            });
        raw.into_iter()
            .flat_map(|(server_id, server_name, commands)| {
                commands.into_iter().map(move |command| LspCommandCandidate {
                    server_id,
                    server_name: server_name.clone(),
                    label: format!("{server_name}: {command}"),
                    command: Arc::from(command.as_str()),
                })
            })
            .collect()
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
        let matches = candidates
            .iter()
            .enumerate()
            .map(|(ix, c)| StringMatch {
                candidate_id: ix,
                string: c.label.clone(),
                positions: Vec::new(),
                score: 0.0,
            })
            .collect();
        Self {
            selector,
            workspace,
            buffer,
            project,
            candidates,
            match_candidates,
            matches,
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
                    .map(|c| StringMatch {
                        candidate_id: c.id,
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
        let lsp_store = self.project.read(cx).lsp_store();

        let task = lsp_store.update(cx, |lsp_store, cx| {
            let still_advertised = lsp_store
                .language_server_for_id(candidate.server_id)
                .and_then(|server| {
                    let capabilities = server.capabilities();
                    capabilities.execute_command_provider.as_ref().map(|opts| {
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
            super::init(cx);
            editor::init(cx);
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
