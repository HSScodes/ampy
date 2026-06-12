//! Background sensor polling so slow platform providers never stall rendering.

use ampy_sensors::{Aggregator, HardwareSnapshot};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

enum Command {
    Configure {
        interval: Duration,
        allow_external_hardware_monitor: bool,
        use_driver_temperature: bool,
    },
    Stop,
}

pub struct SensorWorker {
    commands: Sender<Command>,
    latest_snapshot: Arc<Mutex<Option<HardwareSnapshot>>>,
    join: Option<JoinHandle<()>>,
    interval: Duration,
    allow_external_hardware_monitor: bool,
    use_driver_temperature: bool,
}

impl SensorWorker {
    pub fn new(
        interval: Duration,
        allow_external_hardware_monitor: bool,
        use_driver_temperature: bool,
    ) -> Self {
        Self::spawn(
            interval,
            allow_external_hardware_monitor,
            use_driver_temperature,
            ampy_sensors::default_aggregator,
        )
    }

    fn spawn(
        interval: Duration,
        allow_external_hardware_monitor: bool,
        use_driver_temperature: bool,
        factory: impl Fn(bool, bool) -> Aggregator + Send + 'static,
    ) -> Self {
        let (command_tx, command_rx) = mpsc::channel();
        let latest_snapshot = Arc::new(Mutex::new(None));
        let worker_snapshot = Arc::clone(&latest_snapshot);
        let join = thread::Builder::new()
            .name("sensor-poll".to_owned())
            .spawn(move || {
                run(
                    command_rx,
                    worker_snapshot,
                    interval,
                    allow_external_hardware_monitor,
                    use_driver_temperature,
                    factory,
                );
            })
            .expect("create sensor polling thread");
        Self {
            commands: command_tx,
            latest_snapshot,
            join: Some(join),
            interval,
            allow_external_hardware_monitor,
            use_driver_temperature,
        }
    }

    pub fn configure(
        &mut self,
        interval: Duration,
        allow_external_hardware_monitor: bool,
        use_driver_temperature: bool,
    ) {
        if self.interval == interval
            && self.allow_external_hardware_monitor == allow_external_hardware_monitor
            && self.use_driver_temperature == use_driver_temperature
        {
            return;
        }
        self.interval = interval;
        self.allow_external_hardware_monitor = allow_external_hardware_monitor;
        self.use_driver_temperature = use_driver_temperature;
        let _ = self.commands.send(Command::Configure {
            interval,
            allow_external_hardware_monitor,
            use_driver_temperature,
        });
    }

    pub fn latest(&self) -> Option<HardwareSnapshot> {
        self.latest_snapshot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }
}

impl Drop for SensorWorker {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Stop);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn run(
    commands: Receiver<Command>,
    latest_snapshot: Arc<Mutex<Option<HardwareSnapshot>>>,
    mut interval: Duration,
    mut allow_external_hardware_monitor: bool,
    mut use_driver_temperature: bool,
    factory: impl Fn(bool, bool) -> Aggregator,
) {
    let mut aggregator = factory(allow_external_hardware_monitor, use_driver_temperature);
    loop {
        let snapshot = aggregator.read();
        *latest_snapshot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(snapshot);
        match commands.recv_timeout(interval) {
            Ok(Command::Configure {
                interval: next_interval,
                allow_external_hardware_monitor: next_allow_external,
                use_driver_temperature: next_use_driver,
            }) => {
                interval = next_interval;
                if allow_external_hardware_monitor != next_allow_external
                    || use_driver_temperature != next_use_driver
                {
                    allow_external_hardware_monitor = next_allow_external;
                    use_driver_temperature = next_use_driver;
                    aggregator = factory(allow_external_hardware_monitor, use_driver_temperature);
                }
            }
            Ok(Command::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => return,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ampy_sensors::{HardwareProvider, SensorStatus};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Instant;

    struct FixedProvider;

    impl HardwareProvider for FixedProvider {
        fn name(&self) -> &str {
            "fixed"
        }

        fn poll(&mut self, snapshot: &mut HardwareSnapshot) {
            snapshot.cpu.utilization_percent = 42.0;
            snapshot.cpu.health.mark_available(self.name());
        }
    }

    struct CountingProvider(Arc<AtomicU32>);

    impl HardwareProvider for CountingProvider {
        fn name(&self) -> &str {
            "counter"
        }

        fn poll(&mut self, snapshot: &mut HardwareSnapshot) {
            snapshot.cpu.clock_mhz = Some(self.0.fetch_add(1, Ordering::Relaxed) + 1);
        }
    }

    #[test]
    fn produces_snapshots_without_render_thread_polling() {
        let worker = SensorWorker::spawn(Duration::from_millis(10), false, true, |_, _| {
            Aggregator::new().with(Box::new(FixedProvider))
        });
        let start = Instant::now();
        loop {
            if let Some(snapshot) = worker.latest() {
                assert_eq!(snapshot.cpu.utilization_percent, 42.0);
                assert_eq!(snapshot.cpu.health.status, SensorStatus::Available);
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(1));
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn replaces_unconsumed_snapshot_with_latest_poll() {
        let count = Arc::new(AtomicU32::new(0));
        let worker_count = Arc::clone(&count);
        let worker = SensorWorker::spawn(Duration::from_millis(5), false, true, move |_, _| {
            Aggregator::new().with(Box::new(CountingProvider(Arc::clone(&worker_count))))
        });
        thread::sleep(Duration::from_millis(40));
        let snapshot = worker.latest().expect("latest snapshot");
        assert!(snapshot.cpu.clock_mhz.expect("counter reading") > 1);
    }
}
