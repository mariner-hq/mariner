use super::*;
use crate::models::library::LibraryType;
use crate::test_support::{now_secs, seed_library, seed_scheduled_task, test_db};

#[tokio::test]
async fn seed_and_find_by_kind_subject() {
    let db = test_db().await;
    let lib = seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
    let task = seed_scheduled_task(&db.handle, "scan", Some(lib.id.as_str())).await;

    let found = find_by_kind_subject(&db.pool, "scan", Some(lib.id.as_str()))
        .await
        .expect("query")
        .expect("found");
    assert_eq!(found.id, task.id);
    // A global lookup does not match a scoped task.
    assert!(
        find_by_kind_subject(&db.pool, "scan", None)
            .await
            .expect("query")
            .is_none()
    );
}

#[tokio::test]
async fn mark_run_records_outcome() {
    let db = test_db().await;
    let task = seed_scheduled_task(&db.handle, "stub", None).await;
    let now = now_secs();
    mark_run(
        &db.handle,
        &task.id,
        &RunOutcome {
            last_run_at: now,
            next_run_at: now + 60,
            status: "succeeded",
            error: None,
            duration_ms: 1,
            consecutive_failures: 0,
        },
    )
    .await
    .expect("mark_run");

    let after = find_by_id(&db.pool, &task.id)
        .await
        .expect("query")
        .expect("exists");
    assert_eq!(after.last_status.as_deref(), Some("succeeded"));
    assert_eq!(after.last_run_at, Some(now));
}

#[tokio::test]
async fn recent_runs_is_bounded_by_prune() {
    let db = test_db().await;
    let task = seed_scheduled_task(&db.handle, "stub", None).await;
    let now = now_secs();
    for offset in 0..5 {
        insert_run(
            &db.handle,
            &NewTaskRun {
                id: crate::TaskRunId::new(),
                task_id: task.id.clone(),
                started_at: now + offset,
                finished_at: now + offset,
                status: "succeeded".to_owned(),
                summary: None,
                error: None,
            },
        )
        .await
        .expect("insert_run");
    }
    assert_eq!(recent_runs(&db.pool, &task.id, 10).await.unwrap().len(), 5);

    prune_runs(&db.handle, &task.id, 2).await.expect("prune");
    let remaining = recent_runs(&db.pool, &task.id, 10).await.unwrap();
    assert_eq!(remaining.len(), 2, "only the newest two survive");
    // Newest first.
    assert!(remaining[0].started_at > remaining[1].started_at);
}

#[tokio::test]
async fn delete_by_kind_subject_removes_only_that_scope() {
    let db = test_db().await;
    let scoped = seed_scheduled_task(
        &db.handle,
        "scan",
        Some("11111111-1111-4111-8111-111111111111"),
    )
    .await;
    let global = seed_scheduled_task(&db.handle, "stub", None).await;

    delete_by_kind_subject(&db.handle, "scan", "11111111-1111-4111-8111-111111111111")
        .await
        .expect("delete");

    assert!(find_by_id(&db.pool, &scoped.id).await.unwrap().is_none());
    assert!(find_by_id(&db.pool, &global.id).await.unwrap().is_some());
}
