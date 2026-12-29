use super::*;

fn attachment(path: PathBuf) -> ServedDownload {
    ServedDownload {
        file_size: path.metadata().unwrap().len() as i64,
        file_path: path,
        filename: "source".into(),
        content_type: "video/mp4",
    }
}

#[tokio::test]
async fn concurrent_cold_mints_share_one_index_and_capacity_is_hard_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("first");
    std::fs::write(&path, vec![7; BLOCK + 1]).unwrap();
    let first = attachment(path);
    let index = Index::default();
    let (a, b) = tokio::join!(index.lookup(&first), index.lookup(&first));
    let (a, b) = (a.unwrap().0, b.unwrap().0);
    assert!(Arc::ptr_eq(&a, &b));
    assert_eq!(index.budget.available_permits(), MAX_BLOCKS - 2);
    let etag = a.wait(Duration::from_secs(10)).await.unwrap().unwrap();
    let slots = index.scans.acquire_many(2).await.unwrap();
    assert_eq!(index.lookup(&first).await.unwrap().1, Some(etag));
    let second = dir.path().join("second");
    std::fs::write(&second, "unrelated").unwrap();
    assert!(matches!(
        index.lookup(&attachment(second)).await,
        Err(TransferError::Busy)
    ));
    drop(slots);
    let changed = dir.path().join("new");
    std::fs::write(&changed, vec![8; BLOCK + 1]).unwrap();
    std::fs::rename(changed, &first.file_path).unwrap();
    assert!(matches!(a.open(&first).await, Err(TransferError::Changed)));
    assert!(!Arc::ptr_eq(&index.lookup(&first).await.unwrap().0, &a));
}

#[tokio::test]
async fn owner_budget_counts_distinct_generations_and_releases_failed_scans() {
    use super::super::{Grant, Resource, Transfers};
    use crate::{ItemId, SessionId, UserId};
    use mariner_db::TokenHash;
    use tokio_util::sync::CancellationToken;

    let db = crate::test_support::test_db().await;
    let registry = Arc::new(Transfers {
        owner_blocks: 1,
        ..Transfers::default()
    });
    let first = tempfile::NamedTempFile::new().unwrap();
    let second = tempfile::NamedTempFile::new().unwrap();
    let owner = UserId::new();
    let other = UserId::new();
    let grant = async |file: &tempfile::NamedTempFile, user: &UserId| {
        file.as_file().set_len(1).unwrap();
        let (manifest, _) = registry
            .index
            .lookup(&attachment(file.path().to_owned()))
            .await
            .unwrap();
        manifest
            .wait(Duration::from_secs(5))
            .await
            .unwrap()
            .unwrap();
        Grant {
            original_key: Default::default(),
            attempt: None,
            session: TokenHash::from_raw("session"),
            session_id: SessionId::new(),
            owner: user.clone(),
            resource: Resource::Original(ItemId::new()),
            manifest,
            etag: Default::default(),
            revoked: CancellationToken::new(),
            expires_at: super::super::DownloadService::now() + 60,
        }
    };
    let a = grant(&first, &owner).await;
    let b = grant(&second, &owner).await;
    registry.insert(a.clone(), 1, &db.pool).await.unwrap();
    registry.insert(a.clone(), 1, &db.pool).await.unwrap();
    assert!(matches!(
        registry
            .check_capacity(&owner, &b.manifest.generation)
            .await,
        Err(TransferError::Busy)
    ));
    registry
        .insert(
            Grant {
                owner: other,
                ..b.clone()
            },
            1,
            &db.pool,
        )
        .await
        .unwrap();
    a.manifest.invalid.store(true, Ordering::Release);
    registry.insert(b, 1, &db.pool).await.unwrap();
    assert_eq!(registry.grants.lock().await.len(), 2);
}

#[tokio::test]
async fn only_the_last_revocation_abandons_a_shared_scan() {
    use super::super::{DownloadService, Grant, Resource};
    use crate::{ItemId, SessionId, UserId};
    use mariner_db::TokenHash;
    use tokio_util::sync::CancellationToken;

    let db = crate::test_support::test_db().await;
    for keep_second in [true, false] {
        let mut service = DownloadService::new(db.pool.clone(), PathBuf::new(), 60);
        let (release, rx) = std::sync::mpsc::channel::<()>();
        let rx = std::sync::Mutex::new(rx);
        let index = &mut Arc::get_mut(&mut service.transfers).unwrap().index;
        index.before_io = Arc::new(move || {
            rx.lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(10))
                .unwrap();
        });
        let file = tempfile::NamedTempFile::new().unwrap();
        file.as_file().set_len(BLOCK as u64 + 1).unwrap();
        let source = attachment(file.path().to_owned());
        let resource = Resource::Original(ItemId::new());
        let sessions = [SessionId::new(), SessionId::new()];
        for id in &sessions {
            let (manifest, etag) = service.transfers.index.lookup(&source).await.unwrap();
            assert!(etag.is_none());
            let grant = Grant {
                original_key: Default::default(),
                attempt: None,
                session: TokenHash::from_raw(id.as_str()),
                session_id: id.clone(),
                owner: UserId::new(),
                resource: resource.clone(),
                manifest,
                etag: Default::default(),
                revoked: CancellationToken::new(),
                expires_at: DownloadService::now() + 60,
            };
            service
                .transfers
                .insert(grant, source.file_size, &db.pool)
                .await
                .unwrap();
        }
        service.revoke_tickets(&sessions[0], &resource).await;
        if !keep_second {
            service.revoke_tickets(&sessions[1], &resource).await;
        }
        release.send(()).unwrap();
        let index = &service.transfers.index;
        let _idle = index.scans.acquire_many(2).await.unwrap();
        if keep_second {
            assert!(index.lookup(&source).await.unwrap().1.is_some());
        } else {
            assert!(index.entries.lock().await.is_empty());
            assert_eq!(index.budget.available_permits(), MAX_BLOCKS);
        }
    }
}

#[tokio::test]
async fn pending_wait_disconnect_revocation_and_expiry_release_capacity() {
    use super::super::{DownloadService, Grant, Resource};
    use crate::{ItemId, SessionId, UserId};
    use mariner_db::TokenHash;
    use tokio_util::sync::CancellationToken;

    let db = crate::test_support::test_db().await;
    let service = DownloadService::new(db.pool.clone(), PathBuf::new(), 60);
    let file = tempfile::NamedTempFile::new().unwrap();
    // Hold the sender open to model a slow disk without wall-clock sleeps.
    let (_sender, hashes) = watch::channel(None);
    let manifest = Arc::new(Manifest {
        before_io: Arc::new(|| {}),
        generation: Generation::new(file.path().to_owned(), &file.path().metadata().unwrap())
            .unwrap(),
        invalid: AtomicBool::new(false),
        scan_error: Default::default(),
        hashes,
        _budget: Arc::new(Semaphore::new(1)).try_acquire_owned().unwrap(),
    });
    assert!(manifest.wait(Duration::ZERO).await.unwrap().is_none());
    let resource = Resource::Original(ItemId::new());
    let grant = Grant {
        original_key: Default::default(),
        attempt: None,
        session: TokenHash::from_raw("parent"),
        session_id: SessionId::new(),
        owner: UserId::new(),
        resource: resource.clone(),
        manifest,
        etag: Default::default(),
        revoked: CancellationToken::new(),
        expires_at: DownloadService::now() + 60,
    };
    let token = service
        .transfers
        .insert(grant.clone(), 0, &db.pool)
        .await
        .unwrap()
        .token;
    let pending = || Box::pin(service.await_ticket(&token, &resource));
    let slots = service.transfers.waiters.available_permits();
    let mut disconnected = pending();
    assert!(futures_util::poll!(&mut disconnected).is_pending());
    assert_eq!(service.transfers.waiters.available_permits(), slots - 1);
    drop(disconnected);
    assert_eq!(service.transfers.waiters.available_permits(), slots);
    let mut waiting = pending();
    assert!(futures_util::poll!(&mut waiting).is_pending());
    service.revoke_tickets(&grant.session_id, &resource).await;
    assert!(matches!(waiting.await, Err(TransferError::Unauthorized)));
    let expired = Grant {
        expires_at: DownloadService::now(),
        etag: std::sync::OnceLock::from(String::from("\"old\"")),
        ..grant
    };
    let token = service
        .transfers
        .insert(expired, 0, &db.pool)
        .await
        .unwrap()
        .token;
    assert!(matches!(
        service.open_transfer(&token, &resource).await,
        Err(TransferError::Unauthorized)
    ));
}
