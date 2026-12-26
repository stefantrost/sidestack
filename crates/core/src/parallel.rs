//! Work on many things at once.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use anyhow::{Result, anyhow};

/// What `work` returns for each of `items`, in their order.
pub fn map<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> Result<R> + Sync) -> Result<Vec<R>> {
    let next = AtomicUsize::new(0);
    // Each thread takes the next one, because some take much longer than others.
    let work = || -> Result<Vec<(usize, R)>> {
        let mut done = Vec::new();
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(at) else { return Ok(done) };
            done.push((at, work(item)?));
        }
    };
    let mut done = Vec::with_capacity(items.len());
    thread::scope(|scope| {
        let count = thread::available_parallelism().map_or(1, usize::from).min(items.len());
        let threads: Vec<_> = (0..count).map(|_| scope.spawn(work)).collect();
        for thread in threads {
            done.extend(thread.join().map_err(|_| anyhow!("reading the code crashed"))??);
        }
        anyhow::Ok(())
    })?;
    done.sort_by_key(|(at, _)| *at);
    Ok(done.into_iter().map(|(_, done)| done).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_is_done_in_order_or_fails() {
        let items: Vec<usize> = (0..500).collect();
        assert_eq!(map(&items, |i| Ok(i * 2)).unwrap(), (0..500).map(|i| i * 2).collect::<Vec<_>>());
        assert!(map(&items, |i| if *i == 77 { Err(anyhow!("no")) } else { Ok(()) }).is_err());
        assert_eq!(map(&[], |_: &u8| Ok(())).unwrap(), []);
    }
}
