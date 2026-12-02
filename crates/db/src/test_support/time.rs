// ---------------------------------------------------------------------------
/// Return the current Unix time in seconds.
///
/// In tests this is infallible — `SystemTime::now` always returns a time
/// after `UNIX_EPOCH` on any modern host.
pub fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}
