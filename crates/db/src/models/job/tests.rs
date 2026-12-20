use super::*;
use crate::test_support::{
    SeedMediaMetadata, now_secs, seed_library, seed_media_item, seed_media_metadata_with,
    seed_user, test_db,
};
use crate::{JobId, JobRunId, JobStatus, LibraryType, ProgressUnit, WaitingReason};

/// A deterministic job row: callers control priority/availability/creation
/// order so claim-ordering assertions are not clock-dependent.
fn new_job(
    kind: &str,
    priority: i64,
    available_at: i64,
    created_at: i64,
    dedupe_key: Option<&str>,
) -> NewJob {
    NewJob {
        id: JobId::new(),
        kind: kind.to_owned(),
        subject: None,
        config: "{}".to_owned(),
        priority,
        available_at,
        max_attempts: 0,
        max_interruptions: 2,
        dedupe_key: dedupe_key.map(str::to_owned),
        owner_user_id: None,
        created_at,
    }
}

#[tokio::test]
async fn insert_lands_queued_and_find_round_trips() {
    let db = test_db().await;
    let now = now_secs();
    let job = insert(
        &db.handle,
        &new_job("download_transcode", 0, now, now, None),
    )
    .await
    .expect("insert");

    assert_eq!(job.status, JobStatus::Queued);
    assert_eq!(job.attempts, 0);
    assert_eq!(job.interruptions, 0);
    assert!(!job.cancel_requested);
    assert!(job.started_at.is_none());

    let found = find_by_id(&db.pool, &job.id)
        .await
        .expect("query")
        .expect("exists");
    assert_eq!(found, job);
}

#[tokio::test]
async fn dedupe_key_is_unique_across_active_rows_only() {
    let db = test_db().await;
    let now = now_secs();
    let first = insert(&db.handle, &new_job("download", 0, now, now, Some("k1")))
        .await
        .expect("first insert");

    // A second active row with the same key violates the partial unique index.
    assert!(
        insert(&db.handle, &new_job("download", 0, now, now, Some("k1")))
            .await
            .is_err(),
        "an active duplicate must be rejected"
    );

    // Terminal rows leave the index, so the key is free again.
    let claimed = claim_next(&db.pool, &db.handle, &["download"], now)
        .await
        .expect("claim")
        .expect("claimable");
    assert_eq!(claimed.id, first.id);
    assert!(
        finish(&db.handle, &claimed.id, JobStatus::Succeeded, None, now)
            .await
            .expect("finish")
    );

    insert(&db.handle, &new_job("download", 0, now, now, Some("k1")))
        .await
        .expect("key is reusable after success");
}

#[tokio::test]
async fn claim_follows_priority_then_age_and_respects_kind() {
    let db = test_db().await;
    let now = now_secs();
    let low = insert(&db.handle, &new_job("download", 0, now, now - 10, None))
        .await
        .expect("low");
    let high = insert(&db.handle, &new_job("download", 10, now, now - 5, None))
        .await
        .expect("high");
    let older_same = insert(&db.handle, &new_job("download", 5, now, now - 20, None))
        .await
        .expect("older same priority");
    let other_kind = insert(&db.handle, &new_job("warm_subtitles", 100, now, now, None))
        .await
        .expect("other kind");

    // Priority beats age; then age breaks ties; another kind is never claimed.
    let first = claim_next(&db.pool, &db.handle, &["download"], now)
        .await
        .expect("claim")
        .expect("first");
    assert_eq!(first.id, high.id);
    let second = claim_next(&db.pool, &db.handle, &["download"], now)
        .await
        .expect("claim")
        .expect("second");
    assert_eq!(second.id, older_same.id);
    let third = claim_next(&db.pool, &db.handle, &["download"], now)
        .await
        .expect("claim")
        .expect("third");
    assert_eq!(third.id, low.id);
    assert!(
        claim_next(&db.pool, &db.handle, &["download"], now)
            .await
            .expect("claim")
            .is_none(),
        "no download job remains"
    );

    let kind_only = claim_next(&db.pool, &db.handle, &["warm_subtitles"], now)
        .await
        .expect("claim")
        .expect("other kind is claimable on its own");
    assert_eq!(kind_only.id, other_kind.id);
}

#[tokio::test]
async fn claim_skips_future_and_non_queued_rows() {
    let db = test_db().await;
    let now = now_secs();
    let future = insert(&db.handle, &new_job("download", 0, now + 3_600, now, None))
        .await
        .expect("future");
    assert!(
        claim_next(&db.pool, &db.handle, &["download"], now)
            .await
            .expect("claim")
            .is_none(),
        "a backoff row is not claimable yet"
    );

    let claimed = claim_next(&db.pool, &db.handle, &["download"], now + 3_600)
        .await
        .expect("claim")
        .expect("due at available_at");
    assert_eq!(claimed.id, future.id);

    // The already-running row is not claimable again mid-flight.
    let second = insert(&db.handle, &new_job("download", 50, now, now, None))
        .await
        .expect("second");
    let next = claim_next(&db.pool, &db.handle, &["download"], now)
        .await
        .expect("claim")
        .expect("second claimable");
    assert_eq!(next.id, second.id);
    assert!(
        claim_next(&db.pool, &db.handle, &["download"], now)
            .await
            .expect("claim")
            .is_none(),
        "running jobs are never re-claimed"
    );
}

#[tokio::test]
async fn claim_increments_attempts_once_and_clears_waiting() {
    let db = test_db().await;
    let now = now_secs();
    let job = insert(&db.handle, &new_job("download", 0, now, now, None))
        .await
        .expect("insert");
    assert!(
        set_waiting_reason(
            &db.handle,
            &job.id,
            Some(WaitingReason::PlaybackActive),
            now
        )
        .await
        .expect("park")
    );
    let parked = find_by_id(&db.pool, &job.id).await.unwrap().unwrap();
    assert_eq!(parked.waiting_reason, Some(WaitingReason::PlaybackActive));

    let claimed = claim_next(&db.pool, &db.handle, &["download"], now)
        .await
        .expect("claim")
        .expect("claimable");
    assert_eq!(claimed.status, JobStatus::Running);
    assert_eq!(claimed.attempts, 1, "the claim counts as the first attempt");
    assert!(claimed.started_at.is_some());
    assert_eq!(claimed.waiting_reason, None, "a claimed job is not parked");
}

#[tokio::test]
async fn finish_is_guarded_on_running() {
    let db = test_db().await;
    let now = now_secs();
    let job = insert(&db.handle, &new_job("download", 0, now, now, None))
        .await
        .expect("insert");

    // A queued job cannot be finished — the engine must claim it first.
    assert!(
        !finish(&db.handle, &job.id, JobStatus::Succeeded, None, now)
            .await
            .expect("finish"),
        "queued rows are not finishable"
    );

    claim_next(&db.pool, &db.handle, &["download"], now)
        .await
        .expect("claim")
        .expect("claimable");
    assert!(
        finish(&db.handle, &job.id, JobStatus::Succeeded, None, now)
            .await
            .expect("finish"),
        "a running job records its verdict"
    );
    let done = find_by_id(&db.pool, &job.id).await.unwrap().unwrap();
    assert_eq!(done.status, JobStatus::Succeeded);
    assert_eq!(done.finished_at, Some(now));

    // The second write loses the guard (already terminal) — never a silent
    // overwrite of a recorded verdict.
    assert!(
        !finish(&db.handle, &job.id, JobStatus::Failed, Some("late"), now)
            .await
            .expect("finish"),
        "a terminal row is not finishable again"
    );
    let still = find_by_id(&db.pool, &job.id).await.unwrap().unwrap();
    assert_eq!(still.status, JobStatus::Succeeded);
    assert_eq!(still.error, None);
}

#[tokio::test]
async fn cancel_transitions_queued_and_requests_running_stop() {
    let db = test_db().await;
    let now = now_secs();
    let queued = insert(&db.handle, &new_job("download", 0, now, now, None))
        .await
        .expect("queued");
    assert!(
        cancel_queued(&db.handle, &queued.id, now)
            .await
            .expect("cancel")
    );
    let cancelled = find_by_id(&db.pool, &queued.id).await.unwrap().unwrap();
    assert_eq!(cancelled.status, JobStatus::Cancelled);
    assert_eq!(cancelled.finished_at, Some(now));
    // Idempotent-ish: a second cancel finds nothing to transition.
    assert!(
        !cancel_queued(&db.handle, &queued.id, now)
            .await
            .expect("cancel")
    );

    let running = insert(&db.handle, &new_job("download", 0, now, now, None))
        .await
        .expect("running");
    claim_next(&db.pool, &db.handle, &["download"], now)
        .await
        .expect("claim")
        .expect("claimable");
    assert!(
        !cancel_queued(&db.handle, &running.id, now)
            .await
            .expect("cancel")
    );
    assert!(
        request_cancel(&db.handle, &running.id, now)
            .await
            .expect("request"),
        "a running job records the cancel request"
    );
    let stopping = find_by_id(&db.pool, &running.id).await.unwrap().unwrap();
    assert!(stopping.cancel_requested);
    assert_eq!(
        stopping.status,
        JobStatus::Running,
        "the handler owns the verdict"
    );
}

#[tokio::test]
async fn progress_is_written_only_while_running() {
    let db = test_db().await;
    let now = now_secs();
    let job = insert(&db.handle, &new_job("download", 0, now, now, None))
        .await
        .expect("insert");
    let progress = JobProgress {
        done: 42,
        total: Some(100),
        unit: ProgressUnit::Microseconds,
        rate: Some(1.5),
    };
    assert!(
        !set_progress(&db.handle, &job.id, &progress, now)
            .await
            .expect("progress"),
        "a queued job has no progress cursor"
    );

    claim_next(&db.pool, &db.handle, &["download"], now)
        .await
        .expect("claim")
        .expect("claimable");
    assert!(
        set_progress(&db.handle, &job.id, &progress, now + 1)
            .await
            .expect("progress")
    );
    let running = find_by_id(&db.pool, &job.id).await.unwrap().unwrap();
    assert_eq!(running.progress_done, Some(42));
    assert_eq!(running.progress_total, Some(100));
    assert_eq!(running.progress_unit, Some(ProgressUnit::Microseconds));
    assert_eq!(running.progress_rate, Some(1.5));
}

#[tokio::test]
async fn retry_resets_the_same_row_with_fresh_budgets() {
    let db = test_db().await;
    let now = now_secs();
    let job = insert(&db.handle, &new_job("download", 0, now, now, None))
        .await
        .expect("insert");
    claim_next(&db.pool, &db.handle, &["download"], now)
        .await
        .expect("claim")
        .expect("claimable");
    assert!(
        finish(
            &db.handle,
            &job.id,
            JobStatus::Failed,
            Some("ffmpeg exited 1"),
            now
        )
        .await
        .expect("finish")
    );

    assert!(
        reset_for_retry(&db.pool, &db.handle, &job.id, now + 5)
            .await
            .expect("retry"),
        "failed jobs are retryable"
    );
    let retried = find_by_id(&db.pool, &job.id).await.unwrap().unwrap();
    assert_eq!(retried.id, job.id, "the same row is reused");
    assert_eq!(retried.status, JobStatus::Queued);
    assert_eq!(retried.attempts, 0, "a manual retry grants a fresh budget");
    assert_eq!(retried.error, None);
    assert_eq!(retried.finished_at, None);

    // It is claimable again, and a succeeded job is not retryable.
    claim_next(&db.pool, &db.handle, &["download"], now + 5)
        .await
        .expect("claim")
        .expect("claimable");
    finish(&db.handle, &job.id, JobStatus::Succeeded, None, now + 6)
        .await
        .expect("finish");
    assert!(
        !reset_for_retry(&db.pool, &db.handle, &job.id, now + 7)
            .await
            .expect("retry"),
        "succeeded jobs are never retried in place"
    );
}

#[tokio::test]
async fn interruption_requeue_restores_queue_position_without_a_verdict() {
    let db = test_db().await;
    let now = now_secs();
    let job = insert(&db.handle, &new_job("download", 0, now, now, None))
        .await
        .expect("insert");
    let claimed = claim_next(&db.pool, &db.handle, &["download"], now)
        .await
        .expect("claim")
        .expect("claimable");
    assert_eq!(claimed.attempts, 1);

    assert!(
        requeue_after_interruption(&db.handle, &job.id, 0, 1, now + 2)
            .await
            .expect("requeue"),
        "a running row is requeueable"
    );
    let requeued = find_by_id(&db.pool, &job.id).await.unwrap().unwrap();
    assert_eq!(requeued.status, JobStatus::Queued);
    assert_eq!(requeued.attempts, 0, "an interruption is not a verdict");
    assert_eq!(requeued.interruptions, 1);
    assert_eq!(requeued.started_at, None);
    assert_eq!(requeued.available_at, now + 2);
}

#[tokio::test]
async fn queued_stats_reports_depth_and_next_availability() {
    let db = test_db().await;
    let now = now_secs();
    let empty = queued_stats(&db.pool).await.expect("stats");
    assert_eq!(empty.queued, 0);
    assert_eq!(empty.min_available_at, None);

    insert(&db.handle, &new_job("download", 0, now + 60, now, None))
        .await
        .expect("future");
    insert(&db.handle, &new_job("download", 0, now, now, None))
        .await
        .expect("due");
    let stats = queued_stats(&db.pool).await.expect("stats");
    assert_eq!(stats.queued, 2);
    assert_eq!(stats.min_available_at, Some(now));
}

#[tokio::test]
async fn list_and_count_apply_the_same_filters() {
    let db = test_db().await;
    let now = now_secs();
    let user = seed_user(&db.handle, "queue-viewer", false).await;
    let library = seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
    let item = seed_media_item(&db.handle, &library.id, "/movies/queue-status.mkv").await;
    seed_media_metadata_with(
        &db.handle,
        &item.id,
        "Queue status title",
        SeedMediaMetadata {
            status: Some("Released".to_owned()),
            ..Default::default()
        },
    )
    .await;
    insert(&db.handle, &new_job("download", 0, now, now - 3, None))
        .await
        .expect("a");
    insert(&db.handle, &new_job("download", 0, now, now - 2, None))
        .await
        .expect("b");
    let mut owned = new_job("warm_subtitles", 0, now, now - 1, None);
    owned.owner_user_id = Some(user.id.clone());
    owned.subject = Some(item.id.to_string());
    let owned = insert(&db.handle, &owned).await.expect("owned");

    let by_kind = JobFilter {
        kind: Some("download".to_owned()),
        ..Default::default()
    };
    assert_eq!(list(&db.pool, &by_kind).await.unwrap().len(), 2);
    assert_eq!(count(&db.pool, &by_kind).await.unwrap(), 2);

    let by_owner = JobFilter {
        owner_user_id: Some(user.id.clone()),
        ..Default::default()
    };
    let rows = list(&db.pool, &by_owner).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(count(&db.pool, &by_owner).await.unwrap(), 1);
    assert_eq!(rows[0].id, owned.id);
    assert_eq!(rows[0].subject_title.as_deref(), Some("Queue status title"));

    let by_status = JobFilter {
        status: Some(JobStatus::Queued),
        ..Default::default()
    };
    let rows = list(&db.pool, &by_status).await.unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(count(&db.pool, &by_status).await.unwrap(), 3);
    assert_eq!(rows[0].id, owned.id);
    assert_eq!(rows[0].subject_title.as_deref(), Some("Queue status title"));
    let by_terminal = JobFilter {
        status: Some(JobStatus::Failed),
        ..Default::default()
    };
    assert!(list(&db.pool, &by_terminal).await.unwrap().is_empty());
    assert_eq!(count(&db.pool, &by_terminal).await.unwrap(), 0);

    let combined = JobFilter {
        status: Some(JobStatus::Queued),
        kind: Some("warm_subtitles".to_owned()),
        owner_user_id: Some(user.id.clone()),
        ..Default::default()
    };
    let rows = list(&db.pool, &combined).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(count(&db.pool, &combined).await.unwrap(), 1);
    assert_eq!(rows[0].id, owned.id);

    let all = list(&db.pool, &JobFilter::default()).await.unwrap();
    assert_eq!(all[0].id, owned.id);
}

#[tokio::test]
async fn run_history_is_appended_and_read_newest_first() {
    let db = test_db().await;
    let now = now_secs();
    let job = insert(&db.handle, &new_job("download", 0, now, now, None))
        .await
        .expect("insert");
    for (attempt, status, error) in [
        (1_i64, "failed", Some("interrupted")),
        (2, "succeeded", None),
    ] {
        insert_run(
            &db.handle,
            &NewJobRun {
                id: JobRunId::new(),
                job_id: job.id.clone(),
                attempt,
                started_at: now + attempt,
                finished_at: Some(now + attempt + 1),
                status: status.to_owned(),
                error: error.map(str::to_owned),
                summary: None,
            },
        )
        .await
        .expect("insert_run");
    }

    let runs = recent_runs(&db.pool, &job.id, 10).await.expect("runs");
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].attempt, 2, "newest first");
    assert_eq!(runs[1].error.as_deref(), Some("interrupted"));
}
