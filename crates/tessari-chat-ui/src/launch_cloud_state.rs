//! Pure state machine data for Launch cloud tabs and provider management UI.
//! Holds no GPUI types so reducers and transitions run in plain unit tests.

use std::collections::BTreeMap;

use crate::cloud_state::{CloudProviderFormDraft, CloudProviderRowData, CloudTestResultData};

/// Design variance dial (`0-20` minimal band: zero decorative ornaments).
pub const DESIGN_VARIANCE: u32 = 20;
/// Motion intensity dial (`0-20` minimal band: no spring, no loops).
pub const MOTION_INTENSITY: u32 = 10;
/// Visual density dial (`41-60` balanced product band mapped to Server card padding).
pub const VISUAL_DENSITY: u32 = 60;

/// Tab and panel switches render statically without animated transitions.
pub fn cloud_tab_transition_ms() -> u64 {
    0
}

/// Card padding derived from `Theme.space_1` unit under `VISUAL_DENSITY=60` (`16px x 12px` on 4px grid).
pub fn card_padding_px(unit: f32) -> (f32, f32) {
    (4.0 * unit, 3.0 * unit)
}

/// Launch segmented tabs; `Local model` is the backward-compatible default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum LaunchTab {
    #[default]
    LocalModel,
    CloudProvider,
}

/// Page mode inside `NavSection::ActiveModel` (tabs vs management page).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum LaunchPageMode {
    #[default]
    Tabs,
    CloudProvidersManage,
}

/// Deterministic focus intent emitted by the reducer for keyboard parity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FocusTarget {
    ManageButton,
    BackButton,
    AddButton,
    ApiKey,
    BaseUrl,
}

/// In-flight asynchronous operation kind (pending buttons disable and label themselves).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CloudBusyKind {
    Save,
    Test,
    Fetch,
    Connect,
    Delete,
}

/// Editable text field identifier for `InputEvent::Change` subscriptions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CloudField {
    DisplayName,
    ApiKey,
    BaseUrl,
    CustomHeaders,
    ModelId,
    ModelFilter,
}

/// Classified empty-state subtype (`bgv-designer` ref 31 M2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EmptyCloudKind {
    FirstUse,
    UserCleared,
    NoResults,
    NoPermissions,
    ErrorEmpty,
}

/// Complete ephemeral state for Launch tabs and Cloud providers management.
#[derive(Debug, Clone)]
pub(crate) struct LaunchCloudState {
    pub(crate) tab: LaunchTab,
    pub(crate) mode: LaunchPageMode,
    pub(crate) rows: Vec<CloudProviderRowData>,
    pub(crate) rows_loading: bool,
    pub(crate) rows_loaded: bool,
    pub(crate) rows_error: Option<String>,
    pub(crate) selected_row_id: Option<String>,
    pub(crate) selected_preset_id: String,
    pub(crate) form_open: bool,
    pub(crate) form: CloudProviderFormDraft,
    pub(crate) form_error: Option<String>,
    pub(crate) api_key_error: Option<String>,
    pub(crate) base_url_error: Option<String>,
    pub(crate) model_id: String,
    pub(crate) model_filter: String,
    pub(crate) status_line: Option<String>,
    pub(crate) test_status: Option<CloudTestResultData>,
    pub(crate) row_test_status: BTreeMap<String, String>,
    pub(crate) stale_models_rows: BTreeMap<String, String>,
    pub(crate) confirm_delete_id: Option<String>,
    pub(crate) last_deleted_name: Option<String>,
    pub(crate) busy: Vec<(CloudBusyKind, String)>,
    pub(crate) op_seq: u64,
    pub(crate) focus_request: Option<FocusTarget>,
}

impl Default for LaunchCloudState {
    fn default() -> Self {
        Self {
            tab: LaunchTab::default(),
            mode: LaunchPageMode::default(),
            rows: Vec::new(),
            rows_loading: false,
            rows_loaded: false,
            rows_error: None,
            selected_row_id: None,
            selected_preset_id: "openrouter".to_string(),
            form_open: false,
            form: CloudProviderFormDraft::for_preset("openrouter"),
            form_error: None,
            api_key_error: None,
            base_url_error: None,
            model_id: tessari_chat_types::DEFAULT_KIMI_MODEL_ID.to_string(),
            model_filter: String::new(),
            status_line: None,
            test_status: None,
            row_test_status: BTreeMap::new(),
            stale_models_rows: BTreeMap::new(),
            confirm_delete_id: None,
            last_deleted_name: None,
            busy: Vec::new(),
            op_seq: 0,
            focus_request: None,
        }
    }
}

impl LaunchCloudState {
    /// Returns true when `(kind, target)` operation is currently in flight.
    pub(crate) fn is_busy(&self, kind: CloudBusyKind, target: &str) -> bool {
        self.busy.iter().any(|(k, t)| *k == kind && t == target)
    }
}
