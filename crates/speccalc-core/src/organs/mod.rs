//! The six speccalc organs. Each module is a 1:1 port of
//! `src/speccalc/engines/<slug>.py` and exposes
//! `evaluate(subject, basis) -> Result<Vec<Record>, OrganError>`.

pub mod excavation_monitor;
pub mod formwork_scaffold;
pub mod hazard_scheme_check;
pub mod member_strengthening;
pub mod pavement_mqi;
pub mod steel_member;

use organ_core::basis::Basis;
use organ_core::exit::OrganError;
use organ_core::json::JsonValue;
use organ_core::ledger::Record;
use organ_core::registry::EvaluateFn;

/// Explicit dispatch table: slug -> evaluator (the Rust twin of the legacy
/// `engines/registry.py` table; no dynamic discovery).
pub fn evaluator_for(slug: &str) -> EvaluateFn {
    match slug {
        "excavation-monitor" => excavation_monitor::evaluate,
        "formwork-scaffold" => formwork_scaffold::evaluate,
        "hazard-scheme-check" => hazard_scheme_check::evaluate,
        "member-strengthening" => member_strengthening::evaluate,
        "pavement-mqi" => pavement_mqi::evaluate,
        "steel-member" => steel_member::evaluate,
        _ => unknown_organ,
    }
}

fn unknown_organ(_subject: &JsonValue, _basis: &Basis) -> Result<Vec<Record>, OrganError> {
    Err(OrganError::pack_missing("未注册的器官"))
}
