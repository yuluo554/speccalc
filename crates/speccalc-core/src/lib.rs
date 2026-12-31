//! # speccalc-core
//!
//! Full Rust rewrite of the speccalc Python engine: six organs + the
//! `case init` / `book build|verify|impact` workflow, on top of the shared
//! `organ-core` framework.
//!
//! Determinism contract (identical to the legacy package):
//! * `list` / `check` output is byte-identical to `python -m speccalc.cli`
//! * exit codes 0 / 1 / 2 / 3
//! * frozen organ data packs are byte-identical to `src/speccalc/data/*.json`
//! * book hashes (`sha256` over NFC-normalised canonical JSON) match CPython

pub mod book;
pub mod book_verify;
pub mod impact;
pub mod organs;
pub mod run;
pub mod util;
pub mod workflow;

pub use run::run;

use organ_core::json::{self, JsonValue};
use organ_core::registry::{Pack, Registry};
use std::sync::OnceLock;

pub const PRODUCT: &str = "speccalc";
/// `speccalc.__version__` in the legacy repo (used by `--version`).
pub const PRODUCT_VERSION: &str = "0.1.0.dev0";

const PACKS_JSON: &str = include_str!("../data/packs.json");

/// The explicit registry: metadata comes from the frozen legacy `list --json`
/// manifest, evaluators are wired by slug.
pub fn registry() -> &'static Registry {
    static REG: OnceLock<Registry> = OnceLock::new();
    REG.get_or_init(|| {
        let manifest = json::parse(PACKS_JSON).expect("data/packs.json must be valid JSON");
        let mut reg = Registry::new();
        for item in manifest
            .as_array()
            .expect("data/packs.json must be an array")
        {
            let slug = item.get("slug").and_then(|v| v.as_str()).unwrap_or("");
            let version = item.get("version").and_then(|v| v.as_str()).unwrap_or("");
            let summary = item.get("summary").and_then(|v| v.as_str()).unwrap_or("");
            let fields: Vec<&str> = item
                .get("input_fields")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().filter_map(|x| x.as_str()).collect())
                .unwrap_or_default();
            let pack = Pack::new(slug, version, summary, &fields, organs::evaluator_for(slug))
                .expect("frozen pack manifest must be valid");
            reg.register(pack)
                .expect("frozen pack manifest has no duplicate slugs");
        }
        reg
    })
}

/// Convenience: a pack by slug (exit-3 `PackMissing` when absent).
pub fn get_pack(slug: &str) -> Result<&'static Pack, organ_core::exit::OrganError> {
    registry().get(slug)
}

/// Convenience re-export used by tests/benchmarks.
pub fn list_json() -> JsonValue {
    registry().list_json()
}
