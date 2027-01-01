use super::*;
use tokio::time::{advance, sleep};

#[tokio::test(start_paused = true)]
async fn every_drain_renews_the_deadline_even_over_a_long_slow_playback() {
    let (tx, mut rx) = mpsc::channel(1);
    let progress = Progress::default();
    let grace = Duration::from_secs(300);
    let producer = async {
        for byte in 0..5 {
            send(&tx, vec![byte], &progress, grace).await.unwrap();
        }
    };
    let reader = async {
        for byte in 0..5 {
            sleep(Duration::from_secs(240)).await;
            assert_eq!(rx.recv().await.unwrap().unwrap(), vec![byte]);
        }
    };
    tokio::join!(producer, reader);
    assert!(!progress.blocked.load(Ordering::Acquire));
}

#[tokio::test(start_paused = true)]
async fn only_time_blocked_on_a_full_queue_counts() {
    let (tx, _rx) = mpsc::channel(1);
    let progress = Progress::default();
    let grace = Duration::from_secs(300);
    advance(grace * 2).await;
    send(&tx, vec![1], &progress, grace).await.unwrap();
    let since = Instant::now();
    let result = send(&tx, vec![2], &progress, grace).await;
    assert!(matches!(result, Err(Stop::ConsumerStall(_))));
    assert_eq!(since.elapsed(), grace);
}
