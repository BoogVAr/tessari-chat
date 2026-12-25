//! Pure UI state, DTOs and transitions for the Server page (no GPUI dependency).

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ServerTab {
    #[default]
    Overview,
    Activity,
    Configuration,
    AgentsTools,
}

impl ServerTab {
    pub fn label(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Activity => "Activity",
            Self::Configuration => "Configuration",
            Self::AgentsTools => "Agents & tools",
        }
    }

    pub fn all() -> [Self; 4] {
        [
            Self::Overview,
            Self::Activity,
            Self::Configuration,
            Self::AgentsTools,
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConnectTab {
    #[default]
    ChatCompletions,
    Responses,
    Anthropic,
}

impl ConnectTab {
    pub fn label(self) -> &'static str {
        match self {
            Self::ChatCompletions => "Chat Completions",
            Self::Responses => "Responses",
            Self::Anthropic => "Anthropic",
        }
    }

    pub fn all() -> [Self; 3] {
        [Self::ChatCompletions, Self::Responses, Self::Anthropic]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActivityFilter {
    #[default]
    All,
    Active,
    Done,
    Errors,
}

impl ActivityFilter {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Active => "Active",
            Self::Done => "Done",
            Self::Errors => "Errors",
        }
    }

    pub fn all() -> [Self; 4] {
        [Self::All, Self::Active, Self::Done, Self::Errors]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivityRowStatus {
    Active,
    Done,
    Error,
}

impl ActivityRowStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Active => "Active",
            Self::Done => "Done",
            Self::Error => "Error",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerDraftField {
    Port,
    Prefix,
    ApiKey,
    Cors,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerSettingsData {
    pub host: String,
    pub port: u16,
    pub api_prefix: String,
    pub api_key: String,
    pub share_lan: bool,
    pub auto_start: bool,
    pub cors_origin: String,
    pub trusted_hosts: Vec<String>,
    pub max_in_flight: usize,
    pub rate_limit_per_min: u64,
    pub max_body_bytes: usize,
    pub request_timeout_secs: u64,
}

impl Default for ServerSettingsData {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".to_string(),
            port: 48731,
            api_prefix: "/v1".to_string(),
            api_key: String::new(),
            share_lan: false,
            auto_start: false,
            cors_origin: String::new(),
            trusted_hosts: Vec::new(),
            max_in_flight: 4,
            rate_limit_per_min: 120,
            max_body_bytes: 8 * 1024 * 1024,
            request_timeout_secs: 600,
        }
    }
}

impl ServerSettingsData {
    pub fn base_url_for_port(&self, port: u16) -> String {
        format!("http://{}:{}{}", self.host, port, self.normalized_prefix())
    }

    pub fn bare_url_for_port(&self, port: u16) -> String {
        format!("http://{}:{}", self.host, port)
    }

    pub fn normalized_prefix(&self) -> String {
        self.api_prefix.trim_end_matches('/').to_string()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ServerStatusData {
    pub running: bool,
    pub port: u16,
    pub bind_host: String,
    pub base_url: String,
    pub bare_url: String,
    pub model_id: Option<String>,
    pub api_listening: bool,
    pub model_ready: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ActivityStatsData {
    pub in_flight: u64,
    pub requests: u64,
    pub completed: u64,
    pub errors: u64,
    pub avg_latency_ms: f64,
    pub throughput_tps: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestRowData {
    pub seq: u64,
    pub endpoint: String,
    pub client: String,
    pub model: String,
    pub status: ActivityRowStatus,
    pub started_millis: u64,
    pub latency_ms: u64,
    pub ttft_ms: Option<u64>,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub prompt_preview: String,
    pub reply_preview: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ServerSnippetsData {
    pub chat_completions: String,
    pub responses: String,
    pub anthropic: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ServerSnapshot {
    pub status: ServerStatusData,
    pub settings: ServerSettingsData,
    pub stats: ActivityStatsData,
    pub rows: Vec<RequestRowData>,
    pub snippets: ServerSnippetsData,
    pub context_window: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ServerPageState {
    pub tab: ServerTab,
    pub connect_tab: ConnectTab,
    pub connect_modal_open: bool,
    pub advanced_open: bool,
    pub filter: ActivityFilter,
    pub query: String,
    pub tool_query: String,
    pub selected_seq: Option<u64>,
    pub busy: bool,
    pub error: Option<String>,
    pub notice: Option<String>,
    pub draft_port: String,
    pub draft_prefix: String,
    pub draft_key: String,
    pub draft_cors: String,
    pub draft_share_lan: bool,
    pub draft_auto_start: bool,
    pub dirty_config: bool,
    pub refresh_seq: u64,
    pub snapshot: ServerSnapshot,
    pub integrations: Vec<crate::server_integrations_state::IntegrationToolDto>,
    pub review_tool_id: Option<String>,
    pub guide_tool_id: Option<String>,
    pub review_conflict: Option<String>,
    pub review_error: Option<String>,
}

impl Default for ServerPageState {
    fn default() -> Self {
        Self {
            tab: ServerTab::Overview,
            connect_tab: ConnectTab::ChatCompletions,
            connect_modal_open: false,
            advanced_open: false,
            filter: ActivityFilter::All,
            query: String::new(),
            tool_query: String::new(),
            selected_seq: None,
            busy: false,
            error: None,
            notice: None,
            draft_port: "48731".to_string(),
            draft_prefix: "/v1".to_string(),
            draft_key: String::new(),
            draft_cors: String::new(),
            draft_share_lan: false,
            draft_auto_start: false,
            dirty_config: false,
            refresh_seq: 0,
            snapshot: ServerSnapshot::default(),
            integrations: Vec::new(),
            review_tool_id: None,
            guide_tool_id: None,
            review_conflict: None,
            review_error: None,
        }
    }
}

impl ServerPageState {
    pub fn filtered_rows(&self) -> Vec<&RequestRowData> {
        let q = self.query.trim().to_ascii_lowercase();
        self.snapshot
            .rows
            .iter()
            .filter(|r| match self.filter {
                ActivityFilter::All => true,
                ActivityFilter::Active => r.status == ActivityRowStatus::Active,
                ActivityFilter::Done => r.status == ActivityRowStatus::Done,
                ActivityFilter::Errors => r.status == ActivityRowStatus::Error,
            })
            .filter(|r| {
                q.is_empty()
                    || r.model.to_ascii_lowercase().contains(&q)
                    || r.client.to_ascii_lowercase().contains(&q)
                    || r.endpoint.to_ascii_lowercase().contains(&q)
                    || r.prompt_preview.to_ascii_lowercase().contains(&q)
                    || r.reply_preview.to_ascii_lowercase().contains(&q)
                    || r.error
                        .as_deref()
                        .map(|e| e.to_ascii_lowercase().contains(&q))
                        .unwrap_or(false)
                    || r.seq.to_string() == q
            })
            .collect()
    }

    pub fn effective_selected_seq(&self) -> Option<u64> {
        let rows = self.filtered_rows();
        if let Some(sel) = self.selected_seq {
            if rows.iter().any(|r| r.seq == sel) {
                return Some(sel);
            }
        }
        rows.first().map(|r| r.seq)
    }

    pub fn selected_record(&self) -> Option<&RequestRowData> {
        let seq = self.effective_selected_seq()?;
        self.snapshot.rows.iter().find(|r| r.seq == seq)
    }

    pub fn apply_snapshot(&mut self, seq: u64, snapshot: Box<ServerSnapshot>) -> bool {
        if seq < self.refresh_seq {
            return false;
        }
        self.refresh_seq = seq;
        self.snapshot = *snapshot;
        if !self.dirty_config {
            self.sync_drafts_from_settings();
        }
        let selected_alive = self
            .selected_seq
            .map(|sel| self.snapshot.rows.iter().any(|r| r.seq == sel))
            .unwrap_or(false);
        if !selected_alive {
            self.selected_seq = self.filtered_rows().first().map(|r| r.seq);
        }
        true
    }

    pub fn active_snippet(&self) -> &str {
        match self.connect_tab {
            ConnectTab::ChatCompletions => &self.snapshot.snippets.chat_completions,
            ConnectTab::Responses => &self.snapshot.snippets.responses,
            ConnectTab::Anthropic => &self.snapshot.snippets.anthropic,
        }
    }

    pub fn validate_draft(&self) -> Result<ServerSettingsData, String> {
        let port_text = self.draft_port.trim();
        if port_text.is_empty() || !port_text.chars().all(|c| c.is_ascii_digit()) {
            return Err("Port must be a whole number between 1 and 65535".to_string());
        }
        let port = port_text
            .parse::<u16>()
            .ok()
            .filter(|p| *p > 0)
            .ok_or_else(|| "Port must be a whole number between 1 and 65535".to_string())?;
        let prefix_raw = self.draft_prefix.trim();
        let prefix_norm = prefix_raw.trim_end_matches('/');
        if prefix_norm.len() < 2
            || !prefix_norm.starts_with('/')
            || prefix_raw
                .chars()
                .any(|c| c.is_whitespace() || c == '?' || c == '#' || c.is_control())
        {
            return Err(
                "API prefix must start with /, contain at least one segment and have no spaces, ? or #"
                    .to_string(),
            );
        }
        let cors = self.draft_cors.trim();
        if cors == "*" || cors.chars().any(char::is_whitespace) {
            return Err("CORS origin must be an explicit origin, not *".to_string());
        }
        let mut s = self.snapshot.settings.clone();
        s.port = port;
        s.api_prefix = prefix_norm.to_string();
        s.api_key = self.draft_key.trim().to_string();
        s.cors_origin = cors.to_string();
        s.share_lan = self.draft_share_lan;
        s.auto_start = self.draft_auto_start;
        let loopback = !s.share_lan && matches!(s.host.as_str(), "127.0.0.1" | "localhost" | "::1");
        if !loopback && s.api_key.is_empty() {
            return Err(
                "An API key is required when Share on local network is enabled".to_string(),
            );
        }
        Ok(s)
    }

    pub fn update_draft_field(&mut self, field: ServerDraftField, value: String) {
        match field {
            ServerDraftField::Port => self.draft_port = value,
            ServerDraftField::Prefix => self.draft_prefix = value,
            ServerDraftField::ApiKey => self.draft_key = value,
            ServerDraftField::Cors => self.draft_cors = value,
        }
        self.dirty_config = true;
    }

    pub fn sync_drafts_from_settings(&mut self) {
        self.draft_port = self.snapshot.settings.port.to_string();
        self.draft_prefix = self.snapshot.settings.api_prefix.clone();
        self.draft_key = self.snapshot.settings.api_key.clone();
        self.draft_cors = self.snapshot.settings.cors_origin.clone();
        self.draft_share_lan = self.snapshot.settings.share_lan;
        self.draft_auto_start = self.snapshot.settings.auto_start;
    }
}

impl ServerPageState {
    pub fn filtered_integrations(
        &self,
    ) -> Vec<&crate::server_integrations_state::IntegrationToolDto> {
        let q = self.tool_query.trim().to_ascii_lowercase();
        self.integrations
            .iter()
            .filter(|t| {
                q.is_empty()
                    || t.name.to_ascii_lowercase().contains(&q)
                    || t.tagline.to_ascii_lowercase().contains(&q)
            })
            .collect()
    }

    pub fn open_tool_card(&mut self, tool_id: &str) {
        self.review_conflict = None;
        self.review_error = None;
        let configurable = self
            .integrations
            .iter()
            .find(|t| t.id == tool_id)
            .map(|t| t.configurable)
            .unwrap_or(false);
        if configurable {
            self.review_tool_id = Some(tool_id.to_string());
            self.guide_tool_id = None;
        } else {
            self.guide_tool_id = Some(tool_id.to_string());
            self.review_tool_id = None;
        }
    }

    pub fn context_warning(&self, min_context: u64) -> bool {
        self.snapshot
            .context_window
            .map(|cw| cw < min_context)
            .unwrap_or(false)
    }
}
