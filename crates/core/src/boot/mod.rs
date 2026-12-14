//! Binary-only boot surface. `api` must never reference this.

mod metadata;
mod provider_config;
pub use crate::external::check_external_tools;
pub use mariner_db::maintenance::{checkpoint_wal, quick_check};
pub use mariner_db::models::app_setting;
pub use mariner_db::write_actor::WriteActor;
pub use mariner_db::{
    DbError, MIGRATOR, PoolConfig, init_event_pool, init_event_pool_with, init_pool, init_pool_with,
};
pub use metadata::build_match_gateway;
pub use provider_config::ProviderGatewayRuntime;
