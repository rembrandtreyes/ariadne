//! The MCP server: which tools a client sees, and how calls reach them.

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig,
};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{ErrorData, ServerHandler};

use super::surface;
use super::tools::{self, AriadneService};

/// The tool set a server exposes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToolProfile {
    /// The intent-level tools: `explore`, `impact`, `trace`, `audit`.
    #[default]
    Default,
    /// The 32 single-purpose tools of earlier releases.
    Legacy,
}

impl std::str::FromStr for ToolProfile {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> anyhow::Result<Self> {
        match value {
            "default" => Ok(Self::Default),
            "legacy" => Ok(Self::Legacy),
            other => {
                anyhow::bail!("unknown tool profile `{other}` (expected `default` or `legacy`)")
            }
        }
    }
}

/// An MCP server over one index, exposing one tool profile.
#[derive(Clone)]
pub struct AriadneServer {
    service: AriadneService,
    profile: ToolProfile,
}

impl AriadneServer {
    pub fn new(service: AriadneService, profile: ToolProfile) -> Self {
        Self { service, profile }
    }

    /// The tools this server lists.
    pub fn tools(&self) -> Vec<rmcp::model::Tool> {
        match self.profile {
            ToolProfile::Default => surface::tools(),
            ToolProfile::Legacy => tools::legacy_tools(),
        }
    }

    /// Run one tool of this server's profile.
    pub fn call(&self, request: &CallToolRequestParams) -> CallToolResult {
        // A repository met for the first time has no index yet: say so
        // instead of answering "not found" from an empty one.
        if self.service.freshness().still_building() {
            let reply = serde_json::json!({
                "indexing": true,
                "note": "The index of this repository is being built for the first time. \
                         Ask again in a few seconds; until then use text search.",
            });
            let mut result = CallToolResult::success(vec![ContentBlock::text(reply.to_string())]);
            if self.profile == ToolProfile::Default {
                result.structured_content = Some(reply);
            }
            return result;
        }
        match self.profile {
            ToolProfile::Default => surface::call(&self.service, request),
            ToolProfile::Legacy => self.service.dispatch_legacy(&request.name, request),
        }
    }

    /// Bring the index up to the working tree; see `freshness::reconcile`.
    pub fn reconcile(&self) -> anyhow::Result<super::freshness::Reconciled> {
        self.service.reconcile()
    }

    fn instructions(&self) -> &'static str {
        match self.profile {
            ToolProfile::Default => surface::INSTRUCTIONS,
            ToolProfile::Legacy => tools::LEGACY_INSTRUCTIONS,
        }
    }
}

impl AriadneServer {
    /// What this server says about itself at `initialize`.
    pub fn info(&self) -> ServerConfig {
        let mut config = ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_instructions(self.instructions());
        config.server_info = Implementation::new("ariadne", env!("CARGO_PKG_VERSION"));
        config
    }
}

impl ServerHandler for AriadneServer {
    fn get_info(&self) -> ServerConfig {
        self.info()
    }

    fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> impl std::future::Future<Output = Result<ListToolsResult, ErrorData>> + Send + '_ {
        std::future::ready(Ok(ListToolsResult::with_all_items(self.tools())))
    }

    fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> impl std::future::Future<Output = Result<CallToolResponse, ErrorData>> + Send + '_ {
        std::future::ready(Ok(self.call(&request).into()))
    }
}

/// A tool error the model can read.
pub(crate) fn tool_error(message: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(message)])
}
