//! Wbudowany moduł audytu i rollbacku CoreProtect (`/co inspect`, `/co lookup`, `/co rollback`, `/co restore`, `/co undo`, `/co purge`).
//! Całkowicie wolny od `#[cfg]` i zewnętrznych zależności C; działa identycznie na serwerze, desktopie, Vicie i WASM.

mod commands;
mod query;
mod record;
mod rollback;
mod store;
#[cfg(test)]
mod tests;

pub use commands::cmd_coreprotect;
pub use query::{parse_co_filter, parse_duration_secs, query_records, AuditFilter};
pub use record::{AuditCause, AuditRecord, BulkOpRecord, AUDIT_RECORD_BYTES};
pub use rollback::{execute_rollback, execute_undo, RollbackAction, RollbackSummary};
pub use store::{current_unix_secs, AuditLog};
