pub mod client;
pub mod mapper;
pub mod transport;

use serde::{Deserialize, Serialize};

use crate::config::EnginePreference;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum JsonRpcId {
    Num(i64),
    Str(String),
}

impl std::fmt::Display for JsonRpcId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Num(n) => write!(f, "{n}"),
            Self::Str(s) => write!(f, "{s}"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct AcpModeInfo {
    pub id: String,
    pub name: String,
    pub description: String,
    pub source: String,
}

#[derive(Debug, Clone)]
pub struct AcpSelectChoice {
    pub value: String,
    pub name: String,
    pub description: String,
    pub rate_multiplier: Option<f64>,
    pub effort_levels: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct AcpConfigOption {
    pub id: String,
    pub name: String,
    pub category: String,
    pub current_value: String,
    pub options: Vec<AcpSelectChoice>,
}

#[derive(Debug, Clone)]
pub struct PermissionOptionInfo {
    pub option_id: String,
    pub name: String,
    pub kind: String,
}

#[derive(Debug, Clone)]
pub struct FileDiff {
    pub path: String,
    pub old_text: String,
    pub new_text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolStatus {
    Pending,
    InProgress,
    Completed,
    Failed,
}

impl ToolStatus {
    pub fn from_acp_str(s: &str) -> Self {
        match s {
            "completed" | "success" | "done" => Self::Completed,
            "failed" | "error" | "cancelled" | "rejected" => Self::Failed,
            "in_progress" | "running" => Self::InProgress,
            _ => Self::Pending,
        }
    }
}

#[derive(Debug, Clone)]
pub struct McpToolInfo {
    pub name: String,
    pub description: String,
    pub disabled: bool,
    pub params: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct PowerItem {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone)]
pub struct McpRuntimeStatus {
    pub name: String,
    pub status: String,
    pub scope: String,
    pub tools: Vec<McpToolInfo>,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ToolTagInfo {
    pub source: String,
    pub tag: String,
    pub description: String,
}

#[derive(Debug, Clone)]
pub struct SteeringRuntimeDoc {
    pub name: String,
    pub scope: String,
    pub uri: String,
    pub inclusion: String,
}

#[derive(Debug, Clone)]
pub struct SkillRuntimeItem {
    pub name: String,
    pub description: String,
    pub scope: String,
    pub uri: String,
    pub matched: bool,
    pub tokens: u64,
}

#[derive(Debug, Clone, Default)]
pub struct ContextBreakdown {
    pub usage_pct: f32,
    pub threshold_pct: f32,
    pub builtin_tool_tokens: u64,
    pub mcp_tool_tokens: u64,
    pub prompt_tokens: u64,
    pub response_tokens: u64,
    pub memory_tokens: u64,
    pub matched_files: Vec<(String, u64, bool)>,
}

#[derive(Debug, Clone)]
pub struct PlanStep {
    pub content: String,
    pub status: String,
}

#[derive(Debug, Clone)]
pub struct RemoteSlashCommand {
    pub name: String,
    pub description: String,
    pub input_hint: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SavedSessionSummary {
    pub session_id: String,
    pub title: String,
    pub updated_at: String,
    pub cwd: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameDirection {
    Send,
    Recv,
    Stderr,
}

#[derive(Debug, Clone)]
pub enum SessionEvent {
    Initialized {
        engine: EnginePreference,
        log_dir: Option<String>,
    },
    SessionCreated {
        session_id: String,
        current_mode: Option<String>,
        modes: Vec<AcpModeInfo>,
        config_options: Vec<AcpConfigOption>,
    },
    TextDelta(String),
    ThoughtDelta(String),
    UserReplayDelta(String),
    ToolCallStarted {
        id: String,
        title: String,
        name: String,
        mcp_server: Option<String>,
        kind: String,
        status: ToolStatus,
        input_preview: String,
        diff: Option<FileDiff>,
    },
    ToolCallUpdated {
        id: String,
        title: Option<String>,
        status: Option<ToolStatus>,
        output_preview: Option<String>,
        diff: Option<FileDiff>,
    },
    PlanUpdated(Vec<PlanStep>),
    PermissionRequested {
        rpc_id: JsonRpcId,
        tool_call_id: Option<String>,
        title: String,
        detail: String,
        options: Vec<PermissionOptionInfo>,
    },
    MetadataUpdated {
        credits_delta: Option<f64>,
        credits_total: Option<f64>,
        context_pct: Option<f32>,
        breakdown: Option<ContextBreakdown>,
    },
    McpStatusSnapshot(Vec<McpRuntimeStatus>),
    McpSingleServerUpdate {
        name: String,
        status: String,
        error: Option<String>,
    },
    ToolsChanged(Vec<ToolTagInfo>),
    SteeringChanged(Vec<SteeringRuntimeDoc>),
    SkillsChanged(Vec<SkillRuntimeItem>),
    PowersChanged(Vec<PowerItem>),
    SubagentsChanged(Vec<String>),
    CurrentModeChanged(String),
    ConfigOptionsUpdated(Vec<AcpConfigOption>),
    AvailableCommandsUpdated(Vec<RemoteSlashCommand>),
    SessionsListUpdated(Vec<SavedSessionSummary>),
    ConfigWarning(String),
    TurnFinished {
        stop_reason: String,
        duration_ms: u64,
        credits_delta: Option<f64>,
        credits_total: Option<f64>,
    },
    ProcessExited {
        code: Option<i32>,
    },
    RawLog {
        direction: FrameDirection,
        line: String,
    },
    Error(String),
}
