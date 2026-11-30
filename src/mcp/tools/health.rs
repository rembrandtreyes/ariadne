use rmcp::model::*;

use crate::analysis::health::{self as health_model, HealthInputs};
use crate::graph;

use super::AriadneService;

impl AriadneService {
    pub(crate) fn tool_get_codebase_health(&self) -> CallToolResult {
        let start = std::time::Instant::now();

        // Inputs are gathered one lock at a time (cache → db order for the
        // graph), then graded by the model shared with the dashboard.
        let dead_code_ratio = self
            .with_db(health_model::dead_code_ratio)
            .ok()
            .and_then(Result::ok);
        let cycle_count = self
            .with_cached_graph(|g| Ok(graph::circular::detect_circular_dependencies(g).len()))
            .ok();
        let coupling_strengths = self
            .with_db(health_model::coupling_strengths)
            .ok()
            .and_then(Result::ok);
        let modularities = self
            .with_db(health_model::community_modularities)
            .ok()
            .and_then(Result::ok);

        let report = health_model::compute_codebase_health(HealthInputs {
            dead_code_ratio,
            cycle_count,
            coupling_strengths,
            modularities,
        });

        let elapsed_ms = start.elapsed().as_millis() as u64;

        let result = serde_json::json!({
            "grade": report.grade,
            "dead_code_ratio": report.dead_code_ratio,
            "cycle_count": report.cycle_count,
            "coupling_density": report.coupling_density,
            "modularity_score": report.modularity_score,
            "summary": report.summary,
            "elapsed_ms": elapsed_ms,
            "degraded_fields": report.degraded_fields,
        });

        let json = serde_json::to_string_pretty(&result).unwrap_or_else(|_| "{}".into());
        CallToolResult::success(vec![Content::text(json)])
    }
}
