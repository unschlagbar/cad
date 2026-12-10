//! Work that takes seconds, each job on a thread of its own: its result
//! comes back through the event loop, and a cancelled job's is dropped.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;

pub struct Jobs<T> {
    sender: Sender<(u64, T)>,
    done: Receiver<(u64, T)>,
    /// The running jobs' ids and names, and when each started. A result
    /// whose id is not here was cancelled.
    running: Vec<(u64, String, Instant)>,
    next_id: u64,
    notify: Arc<dyn Fn() + Send + Sync>,
}

impl<T: Send + 'static> Jobs<T> {
    /// `notify` is called on a job's thread once its result is ready.
    pub fn new(notify: Arc<dyn Fn() + Send + Sync>) -> Self {
        let (sender, done) = channel();
        Self {
            sender,
            done,
            running: Vec::new(),
            next_id: 0,
            notify,
        }
    }

    pub fn start(&mut self, name: String, work: impl FnOnce() -> T + Send + 'static) {
        let id = self.next_id;
        self.next_id += 1;
        self.running.push((id, name, Instant::now()));
        let sender = self.sender.clone();
        let notify = self.notify.clone();
        std::thread::spawn(move || {
            if sender.send((id, work())).is_ok() {
                notify();
            }
        });
    }

    /// The results of the jobs that are done and not cancelled, with their
    /// names, in the order they finished.
    pub fn receive(&mut self) -> Vec<(String, T)> {
        let done: Vec<(u64, T)> = self.done.try_iter().collect();
        done.into_iter()
            .filter_map(|(id, result)| {
                let i = self.running.iter().position(|(running, ..)| *running == id)?;
                Some((self.running.remove(i).1, result))
            })
            .collect()
    }

    /// The job running longest, and since when.
    pub fn running(&self) -> Option<(&str, Instant)> {
        self.running.first().map(|(_, name, since)| (name.as_str(), *since))
    }

    /// Cancels the running jobs: their results are dropped when they come.
    /// Returns how many there were.
    pub fn cancel(&mut self) -> usize {
        std::mem::take(&mut self.running).len()
    }
}
