//! Scheduler implementation for task execution timing.

use super::{Schedule, ScheduledTask, TaskEvent};
use chrono::{DateTime, Days, NaiveTime, Utc};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::{Instant, interval};
use tracing::{debug, info, warn};

/// Scheduler for managing task execution timing.
pub struct Scheduler {
    /// Scheduled tasks.
    tasks: Vec<ScheduledTask>,
    /// Event sender.
    event_tx: mpsc::Sender<TaskEvent>,
    /// Event receiver.
    event_rx: Option<mpsc::Receiver<TaskEvent>>,
    /// Running flag.
    running: Arc<AtomicBool>,
}

impl Scheduler {
    /// Creates a new scheduler.
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel(100);
        Self {
            tasks: Vec::new(),
            event_tx: tx,
            event_rx: Some(rx),
            running: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Adds a task to the scheduler.
    pub fn add_task(&mut self, task: ScheduledTask) {
        info!(task = %task.name, "Adding task to scheduler");
        self.tasks.push(task);
    }

    /// Removes a task by name.
    pub fn remove_task(&mut self, name: &str) {
        self.tasks.retain(|t| t.name != name);
    }

    /// Enables a task by name.
    pub fn enable_task(&mut self, name: &str) {
        if let Some(task) = self.tasks.iter_mut().find(|t| t.name == name) {
            task.enabled = true;
        }
    }

    /// Disables a task by name.
    pub fn disable_task(&mut self, name: &str) {
        if let Some(task) = self.tasks.iter_mut().find(|t| t.name == name) {
            task.enabled = false;
        }
    }

    /// Takes the event receiver for processing events.
    pub fn take_receiver(&mut self) -> Option<mpsc::Receiver<TaskEvent>> {
        self.event_rx.take()
    }

    /// Starts the scheduler.
    pub async fn start(&mut self) {
        self.running.store(true, Ordering::SeqCst);

        info!(tasks = self.tasks.len(), "Starting scheduler");

        // Initialize next run times
        let now = Instant::now();
        for task in &mut self.tasks {
            task.next_run = first_run(&task.schedule, now, Utc::now());
        }

        // Main scheduler loop
        let mut check_interval = interval(Duration::from_secs(1));

        while self.running.load(Ordering::SeqCst) {
            check_interval.tick().await;

            let now = Instant::now();

            // Collect events to send
            let mut events_to_send = Vec::new();

            for task in &mut self.tasks {
                if !task.enabled {
                    continue;
                }

                if let Some(next_run) = task.next_run
                    && now >= next_run
                {
                    // Task should run
                    let event = TaskEvent {
                        task_name: task.name.clone(),
                        scheduled_at: next_run,
                        triggered_at: now,
                    };

                    events_to_send.push((task.name.clone(), event));

                    task.last_run = Some(now);
                    task.next_run = run_after(&task.schedule, now, Utc::now());

                    debug!(
                        task = %task.name,
                        next_run = ?task.next_run,
                        "Task triggered"
                    );
                }
            }

            // Send events outside the mutable borrow
            for (task_name, event) in events_to_send {
                if let Err(e) = self.event_tx.send(event).await {
                    warn!(task = %task_name, error = %e, "Failed to send task event");
                }
            }
        }

        info!("Scheduler stopped");
    }

    /// Stops the scheduler.
    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
    }

    /// Gets all tasks.
    pub fn tasks(&self) -> &[ScheduledTask] {
        &self.tasks
    }

    /// Checks if the scheduler is running.
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }
}

impl Default for Scheduler {
    fn default() -> Self {
        Self::new()
    }
}

/// Time of the first run, or `None` if there is none.
fn first_run(schedule: &Schedule, now: Instant, clock: DateTime<Utc>) -> Option<Instant> {
    match schedule {
        Schedule::Interval(delay) | Schedule::Once(delay) => Some(now + *delay),
        Schedule::Daily(times) => times
            .iter()
            .filter_map(|(hour, minute)| {
                let time = NaiveTime::from_hms_opt((*hour).into(), (*minute).into(), 0)?;
                let today = clock.date_naive().and_time(time).and_utc();
                let next = if today > clock {
                    today
                } else {
                    today + Days::new(1)
                };
                (next - clock).to_std().ok()
            })
            .min()
            .map(|delay| now + delay),
    }
}

/// Time of the run after one, or `None` if it was the last.
fn run_after(schedule: &Schedule, now: Instant, clock: DateTime<Utc>) -> Option<Instant> {
    match schedule {
        Schedule::Once(_) => None,
        _ => first_run(schedule, now, clock),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scheduler::ScheduleBuilder;

    #[test]
    fn a_task_scheduled_once_does_not_repeat() {
        let schedule = ScheduleBuilder::once_after(Duration::from_secs(5));
        let now = Instant::now();

        assert_eq!(
            first_run(&schedule, now, Utc::now()),
            Some(now + Duration::from_secs(5))
        );
        assert_eq!(run_after(&schedule, now, Utc::now()), None);
    }

    #[test]
    fn daily_tasks_run_at_the_next_of_their_times() {
        let schedule = ScheduleBuilder::daily_at(vec![(9, 30), (22, 0), (99, 0)]);
        let now = Instant::now();
        let delay = |clock: &str| run_after(&schedule, now, clock.parse().unwrap()).unwrap() - now;

        assert_eq!(delay("2026-01-01T09:00:00Z"), Duration::from_secs(30 * 60));
        assert_eq!(
            delay("2026-01-01T09:30:00Z"),
            Duration::from_secs(12 * 3600 + 30 * 60)
        );
        assert_eq!(
            delay("2026-01-01T23:30:00Z"),
            Duration::from_secs(10 * 3600)
        );
    }

    #[tokio::test]
    async fn test_scheduler_creation() {
        let mut scheduler = Scheduler::new();
        scheduler.add_task(ScheduledTask::new("test", ScheduleBuilder::every_secs(1)));

        assert_eq!(scheduler.tasks().len(), 1);
    }
}
