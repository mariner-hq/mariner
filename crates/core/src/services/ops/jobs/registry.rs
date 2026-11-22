//! `kind -> executor` registry.

use super::JobExecutor;
use std::collections::HashMap;
use std::sync::Arc;

/// `kind -> executor`. Unknown kinds are skipped by the engine so a task
/// written by a newer build never crashes the scheduler.
#[derive(Default, Clone)]
pub struct ExecutorRegistry {
    executors: HashMap<&'static str, Arc<dyn JobExecutor>>,
}

impl ExecutorRegistry {
    /// Discovery metadata for every registered kind (admin dropdown/panel).
    pub fn kind_infos(&self) -> Vec<super::JobKindInfo> {
        let mut kinds: Vec<super::JobKindInfo> = self
            .iter()
            .map(|executor| super::JobKindInfo {
                kind: executor.kind(),
                label: executor.label(),
                requires_subject: executor.requires_subject(),
                default_spec: executor.default_spec(),
                queueable: executor.queue_policy().is_some(),
                concurrency: executor.queue_policy().map(|policy| policy.concurrency),
                priority: executor.queue_policy().map(|policy| policy.priority),
            })
            .collect();
        kinds.sort_by_key(|info| info.kind);
        kinds
    }

    pub fn new() -> Self {
        Self::default()
    }

    /// Build a registry from a job catalog (e.g. [`super::builtin_jobs`]).
    pub fn from_jobs(jobs: Vec<Arc<dyn JobExecutor>>) -> Self {
        let mut registry = Self::default();
        for job in jobs {
            registry.register(job);
        }
        registry
    }

    pub fn register(&mut self, executor: Arc<dyn JobExecutor>) {
        self.executors.insert(executor.kind(), executor);
    }

    pub fn get(&self, kind: &str) -> Option<Arc<dyn JobExecutor>> {
        self.executors.get(kind).cloned()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Arc<dyn JobExecutor>> {
        self.executors.values()
    }
}
