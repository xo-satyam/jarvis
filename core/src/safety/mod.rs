//! Safety subsystem: permission engine, trust boundary, transaction/rollback.

pub mod permissions;
pub mod rollback;
pub mod trust;

pub use permissions::{Decision, PermissionEngine, RiskBand, RiskContext, ToolRisk};
pub use rollback::{Step, Transaction, TxOutcome};
pub use trust::{Source, TrustContext, TrustLevel};
