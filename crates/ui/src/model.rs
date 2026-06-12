//! Display-ready dashboard model that eases raw one-second sensor samples.

use ampy_sensors::HardwareSnapshot;
use std::time::Duration;

#[derive(Debug, Default)]
pub struct AnimatedSnapshot {
    current: HardwareSnapshot,
    target: HardwareSnapshot,
    initialized: bool,
}

impl AnimatedSnapshot {
    pub fn set_target(&mut self, target: HardwareSnapshot) {
        if !self.initialized {
            self.current = target.clone();
            self.initialized = true;
        }
        self.target = target;
    }

    pub fn advance(&mut self, elapsed: Duration, reduced_motion: bool) {
        if !self.initialized {
            return;
        }
        if reduced_motion {
            self.current = self.target.clone();
            return;
        }
        let alpha = (1.0 - (-elapsed.as_secs_f32() * 8.0).exp()).clamp(0.0, 1.0);
        let previous = self.current.clone();
        let mut next = self.target.clone();
        next.cpu.utilization_percent = ease(
            previous.cpu.utilization_percent,
            self.target.cpu.utilization_percent,
            alpha,
        );
        next.cpu.temperature_c = ease_option(
            previous.cpu.temperature_c,
            self.target.cpu.temperature_c,
            alpha,
        );
        next.memory.utilization_percent = ease(
            previous.memory.utilization_percent,
            self.target.memory.utilization_percent,
            alpha,
        );
        next.memory.used_bytes = ease_u64(
            previous.memory.used_bytes,
            self.target.memory.used_bytes,
            alpha,
        );
        for gpu in &mut next.gpus {
            let Some(old) = previous
                .gpus
                .iter()
                .find(|candidate| candidate.id == gpu.id)
            else {
                continue;
            };
            gpu.utilization_percent =
                ease_option(old.utilization_percent, gpu.utilization_percent, alpha);
            gpu.temperature_c = ease_option(old.temperature_c, gpu.temperature_c, alpha);
            gpu.vram_used_bytes = ease_u64(old.vram_used_bytes, gpu.vram_used_bytes, alpha);
        }
        self.current = next;
    }

    #[must_use]
    pub fn current(&self) -> &HardwareSnapshot {
        &self.current
    }
}

fn ease(from: f32, to: f32, alpha: f32) -> f32 {
    from + (to - from) * alpha
}

fn ease_option(from: Option<f32>, to: Option<f32>, alpha: f32) -> Option<f32> {
    match (from, to) {
        (Some(from), Some(to)) => Some(ease(from, to, alpha)),
        (_, value) => value,
    }
}

fn ease_u64(from: Option<u64>, to: Option<u64>, alpha: f32) -> Option<u64> {
    match (from, to) {
        (Some(from), Some(to)) => {
            Some((from as f64 + (to as f64 - from as f64) * f64::from(alpha)) as u64)
        }
        (_, value) => value,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eases_toward_new_readings_and_reduced_motion_snaps() {
        let mut model = AnimatedSnapshot::default();
        let mut first = HardwareSnapshot::demo();
        first.cpu.utilization_percent = 10.0;
        model.set_target(first);
        let mut second = HardwareSnapshot::demo();
        second.cpu.utilization_percent = 90.0;
        model.set_target(second);
        model.advance(Duration::from_millis(16), false);
        assert!(model.current().cpu.utilization_percent > 10.0);
        assert!(model.current().cpu.utilization_percent < 90.0);
        model.advance(Duration::from_millis(16), true);
        assert_eq!(model.current().cpu.utilization_percent, 90.0);
    }
}
