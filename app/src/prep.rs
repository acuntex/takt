//! A worker thread that prepares what a new scene needs, so the drawing loop never waits for it.
//!
//! On the TV rasterising the text and scaling a cover takes a few hundred milliseconds; the loop
//! hands the job over and keeps drawing, and takes the result when it is there.

use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread;

pub struct Worker<J, R> {
    jobs: Sender<J>,
    done: Receiver<R>,
}

impl<J: Send + 'static, R: Send + 'static> Worker<J, R> {
    /// Starts the thread. `setup` runs on it first and its result is lent to every `run`: what is
    /// not `Send` (the fonts) is made there. Of the jobs that queue up while one runs, only the
    /// newest is run: an older scene would be shown for no time at all.
    pub fn spawn<S>(
        setup: impl FnOnce() -> S + Send + 'static,
        run: impl Fn(&S, J) -> R + Send + 'static,
    ) -> Self {
        let (jobs, queue) = channel::<J>();
        let (finished, done) = channel::<R>();
        thread::spawn(move || {
            let state = setup();
            while let Ok(mut job) = queue.recv() {
                while let Ok(newer) = queue.try_recv() {
                    job = newer;
                }
                if finished.send(run(&state, job)).is_err() {
                    return;
                }
            }
        });
        Self { jobs, done }
    }

    pub fn submit(&self, job: J) {
        let _ = self.jobs.send(job);
    }

    /// The oldest result not yet taken, if any.
    pub fn poll(&self) -> Option<R> {
        self.done.try_recv().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    fn wait<R: Send + 'static, J: Send + 'static>(worker: &Worker<J, R>) -> R {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(result) = worker.poll() {
                return result;
            }
            assert!(Instant::now() < until, "no result");
            thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn the_loop_is_not_held_up_while_a_job_runs() {
        let worker = Worker::spawn(
            || (),
            |_, n: u32| {
                thread::sleep(Duration::from_millis(300));
                n
            },
        );
        let started = Instant::now();
        worker.submit(1);
        // Submitting and asking for the result are both instant, the result is not there yet.
        assert!(worker.poll().is_none());
        assert!(started.elapsed() < Duration::from_millis(100));
        assert_eq!(wait(&worker), 1);
    }

    #[test]
    fn only_the_newest_of_the_queued_jobs_runs() {
        let ran = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&ran);
        let worker = Worker::spawn(
            || (),
            move |_, n: u32| {
                log.lock().unwrap().push(n);
                thread::sleep(Duration::from_millis(150));
                n
            },
        );
        worker.submit(1);
        // The first is running when these queue up behind it.
        thread::sleep(Duration::from_millis(50));
        worker.submit(2);
        worker.submit(3);
        assert_eq!(wait(&worker), 1);
        assert_eq!(wait(&worker), 3);
        assert_eq!(*ran.lock().unwrap(), [1, 3]);
    }

    #[test]
    fn what_setup_made_is_lent_to_every_run() {
        let worker = Worker::spawn(|| 40, |base: &i32, n: i32| base + n);
        worker.submit(2);
        assert_eq!(wait(&worker), 42);
    }
}
