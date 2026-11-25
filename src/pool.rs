//! A small bounded worker pool. Repos are independent, so drift checks
//! several at once, but never more than the configured number.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;

/// Calls `f` on every item using at most `workers` threads, and returns the
/// results in the same order as `items`.
pub fn parallel_map<T, R, F>(items: &[T], workers: usize, f: F) -> Vec<R>
where
    T: Sync,
    R: Send,
    F: Fn(&T) -> R + Sync,
{
    let workers = workers.clamp(1, items.len().max(1));
    let next = AtomicUsize::new(0);
    let (sender, receiver) = mpsc::channel();

    // Each worker claims the next unclaimed index until none are left and
    // sends back (index, result). The scope waits for every worker.
    thread::scope(|scope| {
        for _ in 0..workers {
            let sender = sender.clone();
            let (next, f) = (&next, &f);
            scope.spawn(move || {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(index) else {
                        break;
                    };
                    if sender.send((index, f(item))).is_err() {
                        break;
                    }
                }
            });
        }
    });
    // Close the channel so collecting below ends after the last result.
    drop(sender);

    let mut results: Vec<(usize, R)> = receiver.into_iter().collect();
    results.sort_unstable_by_key(|(index, _)| *index);
    results.into_iter().map(|(_, result)| result).collect()
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use super::*;

    #[test]
    fn keeps_input_order() {
        let items: Vec<u64> = (0..50).collect();
        // Later items finish first, so completion order is reversed.
        let out = parallel_map(&items, 8, |&n| {
            thread::sleep(Duration::from_millis(50 - n));
            n * 2
        });
        assert_eq!(out, items.iter().map(|n| n * 2).collect::<Vec<_>>());
    }

    #[test]
    fn never_runs_more_than_the_worker_limit_at_once() {
        let running = AtomicUsize::new(0);
        let peak = AtomicUsize::new(0);
        let items: Vec<usize> = (0..40).collect();

        parallel_map(&items, 3, |_| {
            let now = running.fetch_add(1, Ordering::SeqCst) + 1;
            peak.fetch_max(now, Ordering::SeqCst);
            thread::sleep(Duration::from_millis(5));
            running.fetch_sub(1, Ordering::SeqCst);
        });

        assert_eq!(peak.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn empty_input_and_zero_workers() {
        let none: Vec<u8> = Vec::new();
        assert_eq!(parallel_map(&none, 4, |&n| n), Vec::<u8>::new());
        // Zero workers still makes progress with one.
        assert_eq!(parallel_map(&[1, 2, 3], 0, |&n| n + 1), [2, 3, 4]);
    }
}
