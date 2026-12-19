//! Settings, AI tools (ADR-0134): Start and Stop, "Start when RBS opens", the AI tools
//! token's access and permission, New token, the connection line and recent actions.
//! The server side is `remote_control` (the API thread with optional transports) and
//! `rbs_remote_settings::ai_tools` (`ai-tools.toml`, `agent-token`); `rbs-mcp` is the
//! program the AI tool starts.

use std::path::PathBuf;

use rbs_app::ai_tools::{self, Shell, Tool};
use rbs_remote_settings::Access;
use rbs_remote_settings::ai_tools as ai_settings;
use slint::{ModelRc, VecModel};

use super::{StudioUi, strings};
use rbs_ui::text::Message as Msg;

/// `message` in the window's words.
fn t(message: &Msg) -> String {
    rbs_app::host_text::text(message)
}
use crate::ui::{AiActionRow, Globals};

/// Seconds since the Unix epoch.
pub(super) fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// "14:03:22", local time.
fn time_text(secs: u64) -> String {
    let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
    chrono::DateTime::<chrono::Local>::from(at)
        .format("%H:%M:%S")
        .to_string()
}

impl StudioUi {
    /// "Start": makes sure the token and its file exist, then serves IPC for AI tools
    /// (ADR-0134 decision 2). Fails as a whole, with the reason on the page, when IPC
    /// cannot be served or the settings cannot be written.
    pub fn ai_start(&mut self) {
        if self.ai_started {
            return;
        }
        self.ai_note.clear();
        if self.host.is_none() {
            self.ai_failure = Some(rbs_ui::text::show(
                &rbs_ui::text::Message::app_w_ai_start_once_studio(),
            ));
            return;
        }
        let lock = match rbs_remote_settings::try_lock(&self.config) {
            Ok(Some(lock)) => Some(lock),
            Ok(None) => {
                self.ai_failure = Some(
                    rbs_ui::text::show(
                        &rbs_ui::text::Message::app_w_another_program_rbs_cli_is_changing_the(),
                    )
                    .into(),
                );
                return;
            }
            Err(e) => {
                rbs_core::warn!(
                    rbs_core::log::Area::Remote,
                    "AI tools: settings not locked: {e}"
                );
                None
            }
        };
        let prepared = ai_settings::prepare_start(&self.config);
        let read = ai_settings::read(&self.config);
        drop(lock);
        let prepared = match prepared.and_then(|p| read.map(|ai| (p, ai)).map_err(Into::into)) {
            Ok((p, ai)) => {
                self.ai = ai;
                p
            }
            Err(why) => {
                rbs_core::error!(rbs_core::log::Area::Remote, "AI tools did not start: {why}");
                self.ai_failure = Some(t(&Msg::app_sn_ai_not_started(why.to_string())));
                return;
            }
        };
        if let Some(name) = &prepared.renamed {
            self.ai_note = t(&Msg::app_sn_ai_renamed(name.as_str()));
        } else if prepared.other_kind {
            self.ai_note = t(&Msg::app_sn_ai_other_kind());
        }
        // A renamed user token is in remote-control.toml now.
        self.reload_tokens();
        self.ai_started = true;
        if self.remote_server.is_none() && !self.start_api() {
            self.ai_started = false;
            self.ai_failure = self.remote_failure.take().or_else(|| {
                Some(rbs_ui::text::show(
                    &rbs_ui::text::Message::app_w_ai_did_not_start(),
                ))
            });
            return;
        }
        if let Some(why) = self.serve_ipc() {
            rbs_core::error!(rbs_core::log::Area::Remote, "AI tools did not start: {why}");
            self.ai_started = false;
            self.ai_failure = Some(t(&Msg::app_sn_ai_not_started(why.to_string())));
            if !self.remote.enabled {
                self.stop_remote();
            }
            return;
        }
        self.ai_failure = None;
        self.ai_forward.start();
        self.sync_remote();
        rbs_core::info!(rbs_core::log::Area::Remote, "AI tools started");
    }

    /// Serves IPC if the server does not yet; the reason when it cannot.
    fn serve_ipc(&mut self) -> Option<String> {
        let server = self.remote_server.as_mut()?;
        if server.ipc_endpoint().is_some() {
            return None;
        }
        let endpoint = match rbs_api_ipc::Endpoint::for_current_user() {
            Ok(e) => e,
            Err(why) => return Some(why),
        };
        let shown = endpoint.to_string();
        match server.start_ipc(endpoint) {
            Ok(()) => {
                rbs_core::info!(
                    rbs_core::log::Area::Remote,
                    "AI tools: local IPC at {shown}"
                );
                None
            }
            Err(why) => Some(why),
        }
    }

    /// "Stop": the AI tools token's sessions are closed; with remote control off the
    /// API thread and IPC stop too and the socket is removed.
    pub fn ai_stop(&mut self) {
        if !self.ai_started {
            return;
        }
        self.ai_started = false;
        self.ai_failure = None;
        self.ai_forward.stop();
        self.push_slot();
        self.sync_remote();
        rbs_core::info!(rbs_core::log::Area::Remote, "AI tools stopped");
    }

    /// AI tools stopped by something else than Stop; `why` shows on the page.
    pub(super) fn ai_stopped_by(&mut self, why: &str) {
        self.ai_started = false;
        self.ai_failure = Some(why.to_owned());
        self.ai_forward.stop();
        self.push_slot();
        rbs_core::info!(rbs_core::log::Area::Remote, "AI tools: {why}");
    }

    /// The studio runs: start AI tools when "Start when RBS opens" is on.
    pub fn ai_autostart(&mut self) {
        if self.ai.start_on_open && !self.ai_started {
            self.ai_start();
        }
    }

    /// Reads `ai-tools.toml` again (after `tokens.revoke` of the AI tools token).
    pub(super) fn read_ai(&mut self) {
        match ai_settings::read(&self.config) {
            Ok(ai) => {
                if ai != self.ai {
                    self.ai = ai;
                    self.push_slot();
                }
            }
            Err(why) => rbs_core::warn!(
                rbs_core::log::Area::Remote,
                "AI tools settings not read again: {why}"
            ),
        }
    }

    /// Changes `ai-tools.toml` under the settings lock and gives the server the new
    /// tokens.
    fn change_ai(
        &mut self,
        f: impl FnOnce(&std::path::Path, &mut ai_settings::AiToolsSettings) -> Result<bool, String>,
    ) {
        let lock = match rbs_remote_settings::try_lock(&self.config) {
            Ok(Some(lock)) => Some(lock),
            Ok(None) => {
                self.ai_note = rbs_ui::text::show(
                    &rbs_ui::text::Message::app_w_another_program_rbs_cli_is_changing_the(),
                )
                .into();
                return;
            }
            Err(e) => {
                rbs_core::warn!(
                    rbs_core::log::Area::Remote,
                    "AI tools: settings not locked: {e}"
                );
                None
            }
        };
        let mut ai = match ai_settings::read(&self.config) {
            Ok(ai) => ai,
            Err(why) => {
                self.ai_note = t(&Msg::app_sn_ai_settings_unusable(why.to_string()));
                return;
            }
        };
        match f(&self.config, &mut ai) {
            Ok(true) => {
                if let Err(e) = ai_settings::save(&self.config, &ai) {
                    self.ai_note = t(&Msg::app_sn_ai_settings_not_saved(e.to_string()));
                    return;
                }
            }
            Ok(false) => {}
            Err(why) => {
                self.ai_note = why;
                return;
            }
        }
        // Rotation saves on its own; read what is saved now.
        self.ai = ai_settings::read(&self.config).unwrap_or(ai);
        drop(lock);
        self.ai_note.clear();
        self.push_slot();
    }

    pub fn set_ai_autostart(&mut self, on: bool) {
        self.change_ai(|_, ai| {
            let changed = ai.start_on_open != on;
            ai.start_on_open = on;
            Ok(changed)
        });
    }

    /// 0 View only, 1 Control, 2 Full control. The token's sessions reconnect with
    /// what it allows now.
    pub fn set_ai_access(&mut self, index: i32) {
        let access = match index {
            0 => Access::View,
            2 => Access::Full,
            _ => Access::Control,
        };
        self.change_ai(|_, ai| {
            let irreversible = ai.irreversible;
            Ok(ai.set_access(access, irreversible))
        });
    }

    pub fn set_ai_irreversible(&mut self, on: bool) {
        self.change_ai(|_, ai| {
            let access = ai.access();
            Ok(ai.set_access(access, on))
        });
    }

    /// "New token": the old token stops working; `rbs-mcp` reads the new file on its
    /// next connection.
    pub fn ai_new_token(&mut self) {
        self.change_ai(|config, _| {
            ai_settings::rotate(config)
                .map(|()| false)
                .map_err(|e| e.to_string())
        });
        rbs_core::info!(rbs_core::log::Area::Remote, "AI tools: made a new token");
    }

    pub fn pick_ai_tool(&mut self, index: i32) {
        self.ai_tool = Tool::at(index);
    }

    /// The picked AI tool's configuration file, from this user's environment.
    fn ai_config_file(&self) -> Option<PathBuf> {
        ai_tools::config_file(self.ai_tool, ai_tools::Os::native(), |v| {
            std::env::var(v).ok()
        })
    }

    /// "Show in folder" / "Open folder": the picked AI tool's configuration file, or
    /// its folder while the file does not exist. RBS never writes it (ADR-0134
    /// decision 5).
    pub fn ai_show_config(&self) {
        if let Some(file) = self.ai_config_file() {
            crate::reveal::show_in_folder(&file);
        }
    }

    /// The status line.
    fn ai_status(&self) -> (i32, String) {
        if self.ai_started {
            if self.ai.tokens.is_empty() {
                return (
                    1,
                    rbs_ui::text::show(
                        &rbs_ui::text::Message::app_w_the_ai_tools_token_was_revoked_press(),
                    )
                    .into(),
                );
            }
            let n = self.ai_forward.read().1.len();
            let line = match n {
                0 => t(&Msg::app_sn_ai_none_connected()),
                n => t(&Msg::app_sn_ai_connected(n)),
            };
            return (1, join(&line, &self.ai_note));
        }
        if let Some(why) = &self.ai_failure {
            return (2, join(why, &self.ai_note));
        }
        (
            0,
            join(
                &rbs_ui::text::show(
                    &rbs_ui::text::Message::app_w_stopped_ai_tools_cannot_use_rbs_stopping(),
                ),
                &self.ai_note,
            ),
        )
    }

    /// The connection line, or why there is none.
    fn ai_line(&self) -> Result<ai_tools::Line, String> {
        let exe = std::env::current_exe().map_err(|e| t(&Msg::app_sn_ai_no_self(e.to_string())))?;
        let sandbox = ai_tools::sandbox_from_env(|v| std::env::var(v).ok());
        let mcp = ai_tools::locate_mcp(&exe, sandbox)?;
        let token: PathBuf = ai_settings::token_file(&self.config);
        let token = std::path::absolute(&token).unwrap_or(token);
        Ok(ai_tools::line(self.ai_tool, &mcp, &token, Shell::native()))
    }

    pub(super) fn push_ai(&self, g: &Globals<'_>) {
        g.set_ai_ready(crate::AI_TOOLS_READY);
        let (state, status) = self.ai_status();
        g.set_ai_state(state);
        g.set_ai_status(status.into());
        let (actions, clients) = self.ai_forward.read();
        g.set_ai_clients(strings(clients));
        g.set_ai_autostart(self.ai.start_on_open);
        g.set_ai_access(match self.ai.access() {
            Access::View => 0,
            Access::Control => 1,
            Access::Full => 2,
        });
        g.set_ai_irreversible(self.ai.irreversible);
        g.set_ai_tool_names(strings(
            ai_tools::TOOLS.iter().map(|t| t.label().to_owned()),
        ));
        g.set_ai_tool(
            ai_tools::TOOLS
                .iter()
                .position(|t| *t == self.ai_tool)
                .unwrap_or(0) as i32,
        );
        match self.ai_line() {
            Ok(line) => {
                g.set_ai_where(line.place.into());
                g.set_ai_line_help(line.help.into());
                g.set_ai_line(line.text.into());
                g.set_ai_line_note("".into());
            }
            Err(why) => {
                g.set_ai_where("".into());
                g.set_ai_line_help("".into());
                g.set_ai_line("".into());
                g.set_ai_line_note(why.into());
            }
        }
        let config = self.ai_config_file();
        let (name, folder) = config
            .as_deref()
            .map(|f| {
                (
                    f.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    f.parent()
                        .map(|d| d.display().to_string())
                        .unwrap_or_default(),
                )
            })
            .unwrap_or_default();
        g.set_ai_config_name(name.into());
        g.set_ai_config_folder(folder.into());
        g.set_ai_config_exists(config.is_some_and(|f| f.is_file()));
        let rows: Vec<AiActionRow> = actions
            .iter()
            .map(|a| AiActionRow {
                time: time_text(a.at).into(),
                method: a.method.into(),
                allowed: a.refused.is_none(),
                why: a
                    .refused
                    .map(ai_tools::refusal_text)
                    .unwrap_or_default()
                    .into(),
            })
            .collect();
        g.set_ai_actions(ModelRc::new(VecModel::from(rows)));
    }
}

fn join(a: &str, b: &str) -> String {
    if b.is_empty() {
        a.to_owned()
    } else {
        format!("{a} {b}")
    }
}
