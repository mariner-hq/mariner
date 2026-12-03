//! DB pool init integration test that needs a core service.

#[cfg(test)]
mod tests {
    use mariner_db::models;
    use mariner_db::write_actor::{SqlValue, TableName, WriteActor, WritePriority};

    #[tokio::test]
    async fn init_pool_resets_crash_leftover_running_pipeline_status() {
        // A restart has no live run, so 'running' is a crash leftover: reset it or
        // the next scan skips the catch-up pass.
        let dir = tempfile::tempdir().expect("temp dir");
        let db_path = dir.path().join("test.db");

        let pool = mariner_db::init_pool(&db_path).await.expect("init_pool");
        let (actor, handle) = WriteActor::new(&db_path).await.expect("write actor");
        actor.spawn();
        let lib =
            crate::test_support::seed_library(&handle, "Movies", models::LibraryType::Movie, "")
                .await;
        // Simulate a crash mid-run: both pools left stamped 'running'.
        handle
            .update(
                WritePriority::Low,
                TableName::Libraries,
                vec!["enrichment_status", "probe_status"],
                vec![SqlValue::text("running"), SqlValue::text("running")],
                vec!["id"],
                vec![SqlValue::text(lib.id.as_str())],
            )
            .await
            .expect("stamp running");

        let svc = crate::services::LibraryService::new(pool.clone()).with_write_actor(handle);
        svc.reset_crash_leftover_pipeline_statuses()
            .await
            .expect("reconciliation");

        let stored = models::library::find_by_id(&pool, lib.id)
            .await
            .expect("find library");
        assert_eq!(stored.enrichment_status, models::PipelineStatus::Idle);
        assert_eq!(stored.probe_status, models::PipelineStatus::Idle);
        pool.close().await;
    }
}
