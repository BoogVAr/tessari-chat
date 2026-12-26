//! Pure state machine for SSH Settings page, host registry and chat location picker.

use std::collections::{BTreeMap, BTreeSet};

use tessari_chat_types::{
    validate_port_u32, validate_remote_target_dir, validate_ssh_host_draft, RemoteTarget,
    SshConfigCandidate, SshHost, SshHostDraft,
};

/// Empty-state heading on the SSH hosts page.
pub const EMPTY_TITLE: &str = "No SSH hosts yet";
/// Empty-state helper line on the SSH hosts page.
pub const EMPTY_HELPER: &str = "Connect to a remote host over SSH to create and run projects on it";
/// `+ Add host` primary button label.
pub const ADD_HOST_BUTTON: &str = "+ Add host";
/// Default active tab label in the Add host flow.
pub const TAB_CONFIG_LABEL: &str = "Add from ~/.ssh/config";
/// Manual tab label in the Add host flow.
pub const TAB_MANUAL_LABEL: &str = "Add manually";
/// Text shown on an already-imported config row (non-color).
pub const ADDED_LABEL: &str = "Added";
/// Default non-color connection status before any probe.
pub const STATUS_NOT_TESTED: &str = "Not tested";

/// Segmented tab inside the Add host flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AddHostMode {
    /// Import concrete aliases from `~/.ssh/config` (default active).
    #[default]
    FromConfig,
    /// Enter host details manually.
    Manual,
}

/// Manual form field strings (kept intact on validation or network error).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshManualForm {
    /// Alias / display name.
    pub name: String,
    /// Hostname or IP literal.
    pub hostname: String,
    /// Port text (default `"22"`).
    pub port: String,
    /// Optional username.
    pub username: String,
    /// Optional identity file path string (never file contents).
    pub identity_file: String,
}

impl Default for SshManualForm {
    fn default() -> Self {
        Self {
            name: String::new(),
            hostname: String::new(),
            port: "22".to_string(),
            username: String::new(),
            identity_file: String::new(),
        }
    }
}

impl SshManualForm {
    /// Validates fields and produces a safe `SshHostDraft` or inline error text.
    pub fn to_draft(&self) -> Result<SshHostDraft, String> {
        let port_u32 = self
            .port
            .trim()
            .parse::<u32>()
            .map_err(|_| "Port must be a number between 1 and 65535".to_string())?;
        let port = validate_port_u32(port_u32)
            .map_err(|_| "Port must be a number between 1 and 65535".to_string())?;
        let identity_file = if self.identity_file.trim().is_empty() {
            None
        } else {
            Some(self.identity_file.trim().to_string())
        };
        let draft = SshHostDraft {
            name: self.name.trim().to_string(),
            hostname: self.hostname.trim().to_string(),
            port,
            username: self.username.trim().to_string(),
            identity_file,
            added_from_config: false,
        };
        validate_ssh_host_draft(&draft).map_err(|e| e.to_string())?;
        Ok(draft)
    }
}

/// Pure UI state for SSH hosts registry, Add host flow and chat location picker.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SshUiState {
    /// Active tab of Add host flow.
    pub add_mode: AddHostMode,
    /// Whether `Add host` page is open (`false` = `SSH hosts` list page).
    pub adding_view: bool,
    /// Hosts in the local registry.
    pub hosts: Vec<SshHost>,
    /// Parsed concrete config candidates for preview.
    pub candidates: Vec<SshConfigCandidate>,
    /// Whether config preview is being read.
    pub config_loading: bool,
    /// Whether host list is loading.
    pub hosts_loading: bool,
    /// Manual form field buffer.
    pub manual: SshManualForm,
    /// Inline validation/save error for manual form.
    pub manual_error: Option<String>,
    /// Non-secret general error banner text.
    pub general_error: Option<String>,
    /// Lowercase aliases with an in-flight import (double-click guard).
    pub pending_imports: BTreeSet<String>,
    /// Non-color status text per host id (`Not tested` default).
    pub status_by_id: BTreeMap<String, String>,
    /// Whether initial registry host load already ran for this view.
    pub hosts_loaded_once: bool,
    /// Host id awaiting delete confirmation, if any.
    pub confirm_delete_id: Option<String>,
    /// Whether the chat location dropdown panel is expanded.
    pub picker_open: bool,
    /// Whether `Remote` is the selected mode in the location panel.
    pub picker_remote: bool,
    /// Selected host id for remote folder choice.
    pub picker_host_id: Option<String>,
    /// Remote directory input value (absolute `/...` required on apply).
    pub picker_remote_dir: String,
    /// Last listed entries of the remote directory.
    pub picker_entries: Vec<String>,
    /// Whether remote directory listing is in flight.
    pub picker_loading: bool,
    /// Inline error for location picker.
    pub picker_error: Option<String>,
}

impl SshUiState {
    /// Returns the non-color status label for a host (`Not tested` by default).
    pub fn status_text(&self, host_id: &str) -> String {
        self.status_by_id
            .get(host_id)
            .cloned()
            .unwrap_or_else(|| STATUS_NOT_TESTED.to_string())
    }

    /// Whether a config alias is already present in the registry (case-insensitive).
    pub fn is_added(&self, alias: &str) -> bool {
        self.hosts
            .iter()
            .any(|h| h.name.eq_ignore_ascii_case(alias))
    }
}

/// Subtitle `user@host` or `host` for one config candidate row.
pub fn candidate_subtitle(c: &SshConfigCandidate) -> String {
    if c.username.is_empty() {
        c.hostname.clone()
    } else {
        format!("{}@{}", c.username, c.hostname)
    }
}

/// Chip label on the chat folder bar for current location choice.
pub fn location_chip_label(target: Option<&RemoteTarget>, hosts: &[SshHost]) -> String {
    match target {
        None => "Local machine".to_string(),
        Some(rt) => match hosts.iter().find(|h| h.id == rt.host_id) {
            Some(h) => format!("Remote: {}", h.name),
            None => "Remote".to_string(),
        },
    }
}

fn short_err(text: &str, max_chars: usize) -> String {
    let cleaned: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    cleaned.trim().chars().take(max_chars).collect()
}

/// Pure intents applied by `reduce_ssh_ui`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SshUiMsg {
    /// Open Add host page (defaults to `FromConfig` tab).
    OpenAddHost,
    /// Return to SSH hosts list page.
    CloseAddHost,
    /// Switch Add host tab.
    SelectAddMode(AddHostMode),
    /// Reload `~/.ssh/config` candidates (explicit click only).
    RefreshConfig,
    /// Registry hosts loaded.
    HostsLoaded(Vec<SshHost>),
    /// Config candidates loaded.
    CandidatesLoaded(Vec<SshConfigCandidate>),
    /// Config preview failed.
    CandidatesFailed(String),
    /// Per-row `Add` clicked for a config alias.
    ImportRequested(String),
    /// Host imported successfully.
    ImportSucceeded(SshHost),
    /// Import failed; re-enable row.
    ImportFailed {
        /// Alias attempted.
        alias: String,
        /// Non-secret error text.
        error: String,
    },
    /// Manual `Save` clicked (reads `state.manual`).
    ManualSaveRequested,
    /// Manual host saved successfully.
    ManualSaveSucceeded(SshHost),
    /// Manual host save failed on server.
    ManualSaveFailed(String),
    /// `Delete` clicked on a host card (asks confirmation).
    DeleteRequested(String),
    /// Delete confirmation cancelled.
    CancelDelete,
    /// Delete confirmation accepted.
    ConfirmDelete,
    /// Registry row deleted (remote files never touched).
    DeleteSucceeded(String),
    /// Non-color probe status success.
    ProbeSucceeded(String),
    /// Non-color probe status failure.
    ProbeFailed {
        /// Host id.
        id: String,
        /// Non-secret error text.
        error: String,
    },
    /// Open or close location picker panel.
    PickerSetOpen(bool),
    /// Choose `Local` location (persists immediately).
    PickerChooseLocal,
    /// Choose `Remote` mode in location picker.
    PickerChooseRemote,
    /// Select an SSH host in location picker.
    PickerSelectHost(String),
    /// Remote directory input edited.
    PickerRemoteDirEdited(String),
    /// `Browse` clicked to list remote directory via transport.
    PickerBrowseRequested,
    /// Remote directory listing completed.
    PickerBrowseLoaded(Vec<String>),
    /// Remote directory listing failed.
    PickerBrowseFailed(String),
    /// `Use remote folder` apply clicked.
    PickerApplyRemote,
}

/// Async store effects emitted by `reduce_ssh_ui` for the view to execute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SshUiEffect {
    /// Load registry hosts from DB.
    LoadHosts,
    /// Read and parse `~/.ssh/config` read-only (on explicit user action).
    LoadCandidates,
    /// Import one config candidate into the registry.
    ImportCandidate(SshConfigCandidate),
    /// Add a validated manual draft to the registry.
    AddManualHost(SshHostDraft),
    /// Delete one registry row by id (DB only).
    DeleteHost(String),
    /// Run non-interactive `BatchMode` connection probe.
    TestConnection(String),
    /// List subdirectory entries via SSH transport.
    ListRemoteDir {
        /// Registry host id.
        host_id: String,
        /// Absolute remote directory path.
        remote_dir: String,
    },
    /// Persist chat location (`None` = Local, `Some` = Remote).
    SetChatRemote(Option<RemoteTarget>),
}

/// Applies one intent and returns store effects to run (never mutates outside state).
pub fn reduce_ssh_ui(state: &mut SshUiState, msg: SshUiMsg) -> Vec<SshUiEffect> {
    match msg {
        SshUiMsg::OpenAddHost => {
            state.adding_view = true;
            state.add_mode = AddHostMode::FromConfig;
            state.manual_error = None;
            state.general_error = None;
            state.confirm_delete_id = None;
            state.config_loading = true;
            vec![SshUiEffect::LoadCandidates]
        }
        SshUiMsg::CloseAddHost => {
            state.adding_view = false;
            state.manual_error = None;
            vec![SshUiEffect::LoadHosts]
        }
        SshUiMsg::SelectAddMode(mode) => {
            state.add_mode = mode;
            state.manual_error = None;
            if mode == AddHostMode::FromConfig {
                state.config_loading = true;
                vec![SshUiEffect::LoadCandidates]
            } else {
                Vec::new()
            }
        }
        SshUiMsg::RefreshConfig => {
            state.config_loading = true;
            vec![SshUiEffect::LoadCandidates]
        }
        SshUiMsg::HostsLoaded(hosts) => {
            state.hosts = hosts;
            state.hosts_loading = false;
            Vec::new()
        }
        SshUiMsg::CandidatesLoaded(candidates) => {
            state.candidates = candidates;
            state.config_loading = false;
            Vec::new()
        }
        SshUiMsg::CandidatesFailed(error) => {
            state.config_loading = false;
            state.general_error = Some(short_err(&error, 200));
            Vec::new()
        }
        SshUiMsg::ImportRequested(alias) => {
            if state.is_added(&alias) {
                return Vec::new();
            }
            let key = alias.to_lowercase();
            if state.pending_imports.contains(&key) {
                return Vec::new();
            }
            let Some(cand) = state.candidates.iter().find(|c| c.alias == alias).cloned() else {
                return Vec::new();
            };
            state.pending_imports.insert(key);
            vec![SshUiEffect::ImportCandidate(cand)]
        }
        SshUiMsg::ImportSucceeded(host) => {
            state.pending_imports.remove(&host.name.to_lowercase());
            if !state.is_added(&host.name) {
                state.hosts.push(host);
            }
            state.general_error = None;
            Vec::new()
        }
        SshUiMsg::ImportFailed { alias, error } => {
            state.pending_imports.remove(&alias.to_lowercase());
            state.general_error = Some(format!(
                "Could not add '{alias}': {}",
                short_err(&error, 180)
            ));
            Vec::new()
        }
        SshUiMsg::ManualSaveRequested => match state.manual.to_draft() {
            Ok(draft) => {
                state.manual_error = None;
                vec![SshUiEffect::AddManualHost(draft)]
            }
            Err(err) => {
                state.manual_error = Some(err);
                Vec::new()
            }
        },
        SshUiMsg::ManualSaveSucceeded(host) => {
            if !state.is_added(&host.name) {
                state.hosts.push(host);
            }
            state.manual = SshManualForm::default();
            state.manual_error = None;
            state.adding_view = false;
            Vec::new()
        }
        SshUiMsg::ManualSaveFailed(error) => {
            state.manual_error = Some(short_err(&error, 200));
            Vec::new()
        }
        SshUiMsg::DeleteRequested(id) => {
            state.confirm_delete_id = Some(id);
            Vec::new()
        }
        SshUiMsg::CancelDelete => {
            state.confirm_delete_id = None;
            Vec::new()
        }
        SshUiMsg::ConfirmDelete => match state.confirm_delete_id.take() {
            Some(id) => vec![SshUiEffect::DeleteHost(id)],
            None => Vec::new(),
        },
        SshUiMsg::DeleteSucceeded(id) => {
            state.hosts.retain(|h| h.id != id);
            state.status_by_id.remove(&id);
            state.confirm_delete_id = None;
            Vec::new()
        }
        SshUiMsg::ProbeSucceeded(id) => {
            state.status_by_id.insert(id, "Connected".to_string());
            Vec::new()
        }
        SshUiMsg::ProbeFailed { id, error } => {
            state
                .status_by_id
                .insert(id, format!("Error: {}", short_err(&error, 160)));
            Vec::new()
        }
        SshUiMsg::PickerSetOpen(open) => {
            state.picker_open = open;
            if open {
                state.hosts_loading = true;
                vec![SshUiEffect::LoadHosts]
            } else {
                Vec::new()
            }
        }
        SshUiMsg::PickerChooseLocal => {
            state.picker_remote = false;
            state.picker_open = false;
            state.picker_error = None;
            vec![SshUiEffect::SetChatRemote(None)]
        }
        SshUiMsg::PickerChooseRemote => {
            state.picker_remote = true;
            state.picker_error = None;
            state.hosts_loading = true;
            vec![SshUiEffect::LoadHosts]
        }
        SshUiMsg::PickerSelectHost(host_id) => {
            state.picker_host_id = Some(host_id);
            state.picker_error = None;
            Vec::new()
        }
        SshUiMsg::PickerRemoteDirEdited(dir) => {
            state.picker_remote_dir = dir;
            state.picker_error = None;
            Vec::new()
        }
        SshUiMsg::PickerBrowseRequested => {
            let host_id = state.picker_host_id.clone().unwrap_or_default();
            if host_id.is_empty() || validate_remote_target_dir(&state.picker_remote_dir).is_err() {
                state.picker_error =
                    Some("Choose an SSH host and an absolute remote folder starting with /".into());
                return Vec::new();
            }
            state.picker_loading = true;
            state.picker_error = None;
            vec![SshUiEffect::ListRemoteDir {
                host_id,
                remote_dir: state.picker_remote_dir.clone(),
            }]
        }
        SshUiMsg::PickerBrowseLoaded(entries) => {
            state.picker_entries = entries;
            state.picker_loading = false;
            state.picker_error = None;
            Vec::new()
        }
        SshUiMsg::PickerBrowseFailed(error) => {
            state.picker_loading = false;
            state.picker_error = Some(format!(
                "Could not list remote folder: {}",
                short_err(&error, 160)
            ));
            Vec::new()
        }
        SshUiMsg::PickerApplyRemote => {
            let host_id = state.picker_host_id.clone().unwrap_or_default();
            if host_id.is_empty() {
                state.picker_error = Some(
                    "Choose an SSH host and an absolute remote folder starting with / (without ..)"
                        .to_string(),
                );
                return Vec::new();
            }
            match RemoteTarget::new(host_id, state.picker_remote_dir.clone()) {
                Ok(rt) => {
                    state.picker_error = None;
                    state.picker_open = false;
                    vec![SshUiEffect::SetChatRemote(Some(rt))]
                }
                Err(_) => {
                    state.picker_error =
                        Some("Choose an SSH host and an absolute remote folder starting with / (without ..)".to_string());
                    Vec::new()
                }
            }
        }
    }
}
