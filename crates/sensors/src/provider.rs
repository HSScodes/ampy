use crate::HardwareSnapshot;

pub trait HardwareProvider: Send {
    fn name(&self) -> &str;
    fn poll(&mut self, snapshot: &mut HardwareSnapshot);
}

pub fn fill_if_empty<T>(slot: &mut Option<T>, value: Option<T>) {
    if slot.is_none() {
        *slot = value;
    }
}

#[derive(Default)]
pub struct Aggregator {
    providers: Vec<Box<dyn HardwareProvider>>,
    previous: Option<HardwareSnapshot>,
}

impl Aggregator {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn with(mut self, provider: Box<dyn HardwareProvider>) -> Self {
        self.providers.push(provider);
        self
    }

    pub fn read(&mut self) -> HardwareSnapshot {
        let mut snapshot = HardwareSnapshot::default();
        for provider in &mut self.providers {
            provider.poll(&mut snapshot);
        }
        if let Some(previous) = self.previous.as_ref() {
            preserve_stale_readings(&mut snapshot, previous);
        }
        snapshot.finalize();
        self.previous = Some(snapshot.clone());
        snapshot
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.providers.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.providers.is_empty()
    }
}

fn preserve_stale_readings(current: &mut HardwareSnapshot, previous: &HardwareSnapshot) {
    if current.cpu.health.status == crate::SensorStatus::Unavailable
        && previous.cpu.health.status != crate::SensorStatus::Unavailable
    {
        current.cpu = previous.cpu.clone();
        current.cpu.health.mark_stale("latest CPU poll failed");
    }
    if current.cpu.temperature_health.status == crate::SensorStatus::Unavailable
        && previous.cpu.temperature_health.status != crate::SensorStatus::Unavailable
    {
        current.cpu.temperature_c = previous.cpu.temperature_c;
        current.cpu.temperature_health = previous.cpu.temperature_health.clone();
        current
            .cpu
            .temperature_health
            .mark_stale("latest CPU temperature poll failed");
    }
    if current.memory.health.status == crate::SensorStatus::Unavailable
        && previous.memory.health.status != crate::SensorStatus::Unavailable
    {
        current.memory = previous.memory.clone();
        current
            .memory
            .health
            .mark_stale("latest memory poll failed");
    }
    for previous_gpu in &previous.gpus {
        if !current.gpus.iter().any(|gpu| gpu.id == previous_gpu.id) {
            let mut stale = previous_gpu.clone();
            stale.health.mark_stale("latest GPU poll failed");
            current.gpus.push(stale);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SensorStatus, SystemSnapshot};

    struct SystemProvider;
    impl HardwareProvider for SystemProvider {
        fn name(&self) -> &str {
            "fixed-system"
        }

        fn poll(&mut self, snapshot: &mut HardwareSnapshot) {
            snapshot.system = SystemSnapshot {
                uptime_secs: Some(10),
                process_count: Some(20),
                ..Default::default()
            };
            snapshot.cpu.health.status = SensorStatus::Available;
        }
    }

    #[test]
    fn aggregator_finalizes_health_and_system_data() {
        let mut aggregator = Aggregator::new().with(Box::new(SystemProvider));
        let snapshot = aggregator.read();
        assert_eq!(snapshot.system.uptime_secs, Some(10));
        assert_eq!(snapshot.system.active_sensors, 1);
        assert!(snapshot.system.timestamp_ms > 0);
    }

    #[test]
    fn fill_if_empty_preserves_preferred_value() {
        let mut value = Some(4);
        fill_if_empty(&mut value, Some(9));
        assert_eq!(value, Some(4));
    }

    struct OneShotCpu(bool);
    impl HardwareProvider for OneShotCpu {
        fn name(&self) -> &str {
            "one-shot"
        }

        fn poll(&mut self, snapshot: &mut HardwareSnapshot) {
            if !self.0 {
                snapshot.cpu.utilization_percent = 42.0;
                snapshot.cpu.health.mark_available(self.name());
                self.0 = true;
            }
        }
    }

    #[test]
    fn failed_poll_retains_stale_reading() {
        let mut aggregator = Aggregator::new().with(Box::new(OneShotCpu(false)));
        assert_eq!(aggregator.read().cpu.utilization_percent, 42.0);
        let stale = aggregator.read();
        assert_eq!(stale.cpu.utilization_percent, 42.0);
        assert_eq!(stale.cpu.health.status, SensorStatus::Stale);
        assert!(stale.cpu.health.last_success_ms.is_some());
    }
}
