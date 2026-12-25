//! 翻訳の中止。ページを移るたびに新しい Ticket を作ると、それまでの Ticket は無効になる。
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Default)]
pub struct Jobs(Arc<AtomicU64>);

#[derive(Clone)]
pub struct Ticket {
    current: Arc<AtomicU64>,
    mine: u64,
}

impl Jobs {
    /// 進行中の翻訳を無効にして、新しい翻訳を始める
    pub fn start(&self) -> Ticket {
        let mine = self.0.fetch_add(1, Ordering::SeqCst) + 1;
        Ticket { current: self.0.clone(), mine }
    }
    /// 進行中の翻訳を無効にする
    pub fn cancel(&self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

impl Ticket {
    pub fn is_cancelled(&self) -> bool {
        self.current.load(Ordering::SeqCst) != self.mine
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newer_job_cancels_older() {
        let jobs = Jobs::default();
        let a = jobs.start();
        assert!(!a.is_cancelled());
        let b = jobs.start();
        assert!(a.is_cancelled() && !b.is_cancelled());
        jobs.cancel();
        assert!(b.is_cancelled());
    }
}
