//! Work on many files at once.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

/// Room for functions that call themselves for each level of the code. There are at most
/// [`MAX_DEPTH`](crate::syntax::MAX_DEPTH) of them.
const STACK: usize = 64 << 20;

/// What `work` returns for each of `items`, in their order.
pub(crate) fn map<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    // Each thread takes the next one, because some take much longer than others.
    let work = || {
        let next = || next.fetch_add(1, Ordering::Relaxed);
        let items = std::iter::from_fn(|| Some(next()).and_then(|at| Some((at, items.get(at)?))));
        items.map(|(at, item)| (at, work(item))).collect::<Vec<_>>()
    };
    let mut done = Vec::with_capacity(items.len());
    thread::scope(|scope| {
        let count = thread::available_parallelism().map_or(1, usize::from).min(items.len());
        let start = |_| thread::Builder::new().stack_size(STACK).spawn_scoped(scope, work);
        let threads: Vec<_> = (0..count).map(start).collect();
        for thread in threads {
            let found = thread.expect("threads can be started").join();
            // What went wrong there is the caller's to know.
            done.extend(found.unwrap_or_else(|panic| std::panic::resume_unwind(panic)));
        }
    });
    done.sort_by_key(|(at, _)| *at);
    done.into_iter().map(|(_, done)| done).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_is_done_in_order() {
        let items: Vec<usize> = (0..500).collect();
        assert_eq!(map(&items, |i| i * 2), (0..500).map(|i| i * 2).collect::<Vec<_>>());
        assert_eq!(map(&[], |_: &u8| 1), [0; 0]);
    }
}
