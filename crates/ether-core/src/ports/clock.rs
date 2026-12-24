pub trait Clock: Send + Sync {
    fn now_unix_millis(&self) -> u64;

    fn now_unix_secs(&self) -> u64 {
        self.now_unix_millis() / 1000
    }
}
