//! Veteran model, umadump parser, filter engine and affinity.
//!
//! A port of UmaGluer's `src/veterans/{model,umadump,filters,affinity}.ts`. The behaviour must
//! match UmaGluer exactly (see `tests/oracle.rs`); where the TypeScript has a quirk, the port
//! keeps it and says so.

pub mod affinity;
pub mod filters;
pub mod gamedata;
pub mod inputs;
pub mod model;
pub mod umadump;

pub use affinity::{TargetAffinity, best_target_affinity, g1_bonus, target_affinity};
pub use filters::{
    Condition, Filter, FilterContext, Scope, SparkCondition, SparkTarget, TargetContext,
    condition_value, is_hidden, normalize_condition, parse_filters, parse_filters_value,
    parse_targets, passes_filter, spark_stars,
};
pub use gamedata::GameData;
pub use model::{BlueSpark, PinkSpark, TypedSpark, Uma, Veteran, WhiteKey, sort_by_acquired};
pub use umadump::{UmadumpError, UmadumpResult, read_umadump};
