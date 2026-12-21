use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
pub const CAPACITY: usize = 4;
pub struct Pool {
    free: Receiver<Vec<u8>>,
    pub recycle: SyncSender<Vec<u8>>,
}
impl Default for Pool {
    fn default() -> Self {
        let (recycle, free) = sync_channel(CAPACITY);
        for _ in 0..CAPACITY {
            recycle.try_send(Vec::new()).unwrap();
        }
        Self { free, recycle }
    }
}
impl Pool {
    pub fn take(&self) -> Option<Vec<u8>> {
        self.free.try_recv().ok()
    }
}
#[test]
fn exhausted_pool_does_not_allocate() {
    let pool = Pool::default();
    for _ in 0..CAPACITY {
        assert!(pool.take().is_some());
    }
    assert!(pool.take().is_none());
    pool.recycle.try_send(vec![1]).unwrap();
    assert_eq!(pool.take(), Some(vec![1]));
}
