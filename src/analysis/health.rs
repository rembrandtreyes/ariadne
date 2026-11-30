//! Codebase health grade: the one model behind both MCP
//! `get_codebase_health` and the dashboard's `/api/overview`, so an agent and
//! a human looking at the same index get the same verdict.

use crate::db::{query, Database};
use crate::graph::CallGraph;

/// Grade thresholds: each metric maps to a 0–100 score via threshold bands.
/// Overall grade = average of available metric scores.
/// A: >=85, B: >=70, C: >=55, D: >=40, F: <40
const GRADE_A: f64 = 85.0;
const GRADE_B: f64 = 70.0;
const GRADE_C: f64 = 55.0;
const GRADE_D: f64 = 40.0;

/// Dead code ratio thresholds: <5% excellent, <15% acceptable, >30% poor.
const DEAD_CODE_EXCELLENT: f64 = 0.05;
const DEAD_CODE_ACCEPTABLE: f64 = 0.15;

/// Coupling density thresholds (average strength of top pairs).
const COUPLING_LOW: f64 = 0.3;
const COUPLING_HIGH: f64 = 0.6;

/// Number of top coupling pairs averaged into the coupling density.
pub const COUPLING_SAMPLE: usize = 50;

fn metric_score_dead_code(ratio: f64) -> f64 {
    if ratio <= DEAD_CODE_EXCELLENT {
        100.0
    } else if ratio <= DEAD_CODE_ACCEPTABLE {
        70.0
    } else {
        30.0
    }
}

fn metric_score_cycles(count: usize) -> f64 {
    match count {
        0 => 100.0,
        1..=2 => 70.0,
        3..=5 => 50.0,
        _ => 20.0,
    }
}

fn metric_score_coupling(density: f64) -> f64 {
    if density <= COUPLING_LOW {
        100.0
    } else if density <= COUPLING_HIGH {
        60.0
    } else {
        25.0
    }
}

fn metric_score_modularity(score: f64) -> f64 {
    // Modularity scores range 0.0–1.0; higher is better.
    (score * 100.0).clamp(0.0, 100.0)
}

fn compute_grade(scores: &[f64]) -> &'static str {
    if scores.is_empty() {
        return "C"; // No data defaults to middle grade
    }
    let avg = scores.iter().sum::<f64>() / scores.len() as f64;
    if avg >= GRADE_A {
        "A"
    } else if avg >= GRADE_B {
        "B"
    } else if avg >= GRADE_C {
        "C"
    } else if avg >= GRADE_D {
        "D"
    } else {
        "F"
    }
}

fn generate_summary(
    grade: &str,
    dead_code_ratio: Option<f64>,
    cycle_count: Option<usize>,
    coupling_density: Option<f64>,
    modularity_score: Option<f64>,
) -> String {
    let mut concerns = Vec::new();
    if let Some(r) = dead_code_ratio {
        if r > DEAD_CODE_ACCEPTABLE {
            concerns.push(format!("high dead code ({:.0}%)", r * 100.0));
        }
    }
    if let Some(c) = cycle_count {
        if c > 2 {
            concerns.push(format!("{c} circular dependencies"));
        }
    }
    if let Some(d) = coupling_density {
        if d > COUPLING_HIGH {
            concerns.push(format!("tight coupling (avg {d:.2})"));
        }
    }
    if let Some(m) = modularity_score {
        if m < 0.4 {
            concerns.push(format!("low modularity ({m:.2})"));
        }
    }

    if concerns.is_empty() {
        format!("This codebase scores a {grade} with no major concerns detected.")
    } else {
        format!(
            "This codebase scores a {grade}. Key concerns: {}.",
            concerns.join(", ")
        )
    }
}

fn round3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

/// Raw inputs to the health model. `None` means the input could not be
/// gathered; that metric is then reported in `degraded_fields`.
#[derive(Debug, Clone, Default)]
pub struct HealthInputs {
    /// Dead symbols / all symbols.
    pub dead_code_ratio: Option<f64>,
    /// Number of symbol-level call cycles (SCCs of size > 1).
    pub cycle_count: Option<usize>,
    /// Strengths of the top coupling pairs (may be empty).
    pub coupling_strengths: Option<Vec<f64>>,
    /// Modularity of each detected community (may be empty).
    pub modularities: Option<Vec<f64>>,
}

/// The graded health verdict.
#[derive(Debug, Clone)]
pub struct CodebaseHealth {
    pub grade: &'static str,
    pub dead_code_ratio: Option<f64>,
    pub cycle_count: Option<usize>,
    pub coupling_density: Option<f64>,
    pub modularity_score: Option<f64>,
    pub summary: String,
    pub degraded_fields: Vec<String>,
}

/// Grade a codebase from its health inputs.
pub fn compute_codebase_health(inputs: HealthInputs) -> CodebaseHealth {
    let mut degraded_fields = Vec::new();
    let mut scores = Vec::new();

    // 1. Dead code ratio: scored unrounded, reported to 3 decimals.
    let dead_code_ratio = match inputs.dead_code_ratio {
        Some(ratio) => {
            scores.push(metric_score_dead_code(ratio));
            Some(round3(ratio))
        }
        None => {
            degraded_fields.push("dead_code_ratio".to_string());
            None
        }
    };

    // 2. Cycle count
    let cycle_count = match inputs.cycle_count {
        Some(count) => {
            scores.push(metric_score_cycles(count));
            Some(count)
        }
        None => {
            degraded_fields.push("cycle_count".to_string());
            None
        }
    };

    // 3. Coupling density (average strength of the top pairs)
    let coupling_density = match inputs.coupling_strengths {
        Some(strengths) if !strengths.is_empty() => {
            let avg = round3(strengths.iter().sum::<f64>() / strengths.len() as f64);
            scores.push(metric_score_coupling(avg));
            Some(avg)
        }
        Some(_) => {
            scores.push(100.0); // No coupling data = no coupling problems
            Some(0.0)
        }
        None => {
            degraded_fields.push("coupling_density".to_string());
            None
        }
    };

    // 4. Modularity score (average across communities)
    let modularity_score = match inputs.modularities {
        Some(mods) if !mods.is_empty() => {
            let avg = round3(mods.iter().sum::<f64>() / mods.len() as f64);
            scores.push(metric_score_modularity(avg));
            Some(avg)
        }
        // No communities detected — neutral, not scored
        Some(_) => Some(0.0),
        None => {
            degraded_fields.push("modularity_score".to_string());
            None
        }
    };

    let grade = compute_grade(&scores);
    let summary = generate_summary(
        grade,
        dead_code_ratio,
        cycle_count,
        coupling_density,
        modularity_score,
    );

    CodebaseHealth {
        grade,
        dead_code_ratio,
        cycle_count,
        coupling_density,
        modularity_score,
        summary,
        degraded_fields,
    }
}

/// Fraction of symbols flagged dead (0 for an empty index).
pub fn dead_code_ratio(db: &Database) -> anyhow::Result<f64> {
    let dead = query::count_dead(db)?;
    let total: i64 = db
        .conn()
        .query_row("SELECT COUNT(*) FROM symbols", [], |row| row.get(0))?;
    Ok(if total > 0 {
        dead as f64 / total as f64
    } else {
        0.0
    })
}

/// Strengths of the top coupling pairs that feed the coupling density.
pub fn coupling_strengths(db: &Database) -> anyhow::Result<Vec<f64>> {
    Ok(query::get_top_couplings(db, COUPLING_SAMPLE)?
        .iter()
        .map(|r| r.strength)
        .collect())
}

/// Modularity of every detected community.
pub fn community_modularities(db: &Database) -> anyhow::Result<Vec<f64>> {
    Ok(query::get_communities(db)?
        .iter()
        .map(|c| c.modularity)
        .collect())
}

/// Gather the inputs from a database and its call graph, then grade.
pub fn codebase_health(db: &Database, graph: &CallGraph) -> CodebaseHealth {
    compute_codebase_health(HealthInputs {
        dead_code_ratio: dead_code_ratio(db).ok(),
        cycle_count: Some(crate::graph::circular::detect_circular_dependencies(graph).len()),
        coupling_strengths: coupling_strengths(db).ok(),
        modularities: community_modularities(db).ok(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_inputs_degrade_every_field() {
        let h = compute_codebase_health(HealthInputs::default());
        assert_eq!(h.grade, "C");
        assert_eq!(h.degraded_fields.len(), 4);
    }

    #[test]
    fn clean_codebase_scores_a() {
        let h = compute_codebase_health(HealthInputs {
            dead_code_ratio: Some(0.01),
            cycle_count: Some(0),
            coupling_strengths: Some(vec![]),
            modularities: Some(vec![0.8]),
        });
        assert_eq!(h.grade, "A");
        assert!(h.summary.contains("no major concerns"), "{}", h.summary);
        assert!(h.degraded_fields.is_empty());
    }
}
