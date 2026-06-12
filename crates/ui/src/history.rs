//! Ring-buffer history for the equalizer/graph mode.
//!
//! Mirrors the Python `deque(maxlen=...)` history buffers (`h_cpu`, `h_ram`, ...).
//! Values are percentages on a `0.0..=100.0` scale. Backed by `Vec` so callers get
//! cheap immutable slice access (oldest first) for rendering.

use ampy_sensors::HardwareSnapshot;

#[derive(Debug)]
struct Series {
    cap: usize,
    data: Vec<f32>,
}

impl Series {
    fn new(cap: usize) -> Self {
        Self {
            cap,
            data: Vec::with_capacity(cap),
        }
    }
    fn push(&mut self, v: f32) {
        if self.data.len() == self.cap {
            self.data.remove(0);
        }
        self.data.push(v.clamp(0.0, 100.0));
    }

    fn push_if_available(&mut self, value: Option<f32>) {
        if let Some(value) = value {
            self.push(value);
        }
    }

    fn resize(&mut self, cap: usize) {
        let cap = cap.max(1);
        if self.data.len() > cap {
            self.data.drain(..self.data.len() - cap);
        }
        self.cap = cap;
        if self.data.capacity() < cap {
            self.data.reserve(cap - self.data.capacity());
        }
    }

    fn peak(&self) -> f32 {
        self.data.iter().copied().fold(0.0, f32::max)
    }

    fn average(&self) -> f32 {
        if self.data.is_empty() {
            0.0
        } else {
            self.data.iter().sum::<f32>() / self.data.len() as f32
        }
    }
}

/// Fixed-capacity history for the four graphed metrics.
#[derive(Debug)]
pub struct History {
    cpu: Series,
    ram: Series,
    gpu: Series,
    vram: Series,
}

impl History {
    /// Creates history holding up to `cap` samples per metric.
    #[must_use]
    pub fn new(cap: usize) -> Self {
        let cap = cap.max(1);
        Self {
            cpu: Series::new(cap),
            ram: Series::new(cap),
            gpu: Series::new(cap),
            vram: Series::new(cap),
        }
    }

    /// Appends one sample from a metrics snapshot.
    pub fn push(&mut self, snapshot: &HardwareSnapshot) {
        self.cpu.push_if_available(
            (snapshot.cpu.health.status != ampy_sensors::SensorStatus::Unavailable)
                .then_some(snapshot.cpu.utilization_percent),
        );
        self.ram.push_if_available(
            (snapshot.memory.health.status != ampy_sensors::SensorStatus::Unavailable)
                .then_some(snapshot.memory.utilization_percent),
        );
        let gpu = snapshot.selected_gpu();
        self.gpu
            .push_if_available(gpu.and_then(|gpu| gpu.utilization_percent));
        self.vram
            .push_if_available(gpu.and_then(|gpu| gpu.vram_percent()));
    }

    /// Changes the session history window while preserving the newest samples.
    pub fn resize(&mut self, cap: usize) {
        self.cpu.resize(cap);
        self.ram.resize(cap);
        self.gpu.resize(cap);
        self.vram.resize(cap);
    }

    #[must_use]
    pub fn capacity(&self) -> usize {
        self.cpu.cap
    }

    /// CPU history (oldest first).
    #[must_use]
    pub fn cpu(&self) -> &[f32] {
        &self.cpu.data
    }
    /// RAM history.
    #[must_use]
    pub fn ram(&self) -> &[f32] {
        &self.ram.data
    }
    /// GPU history.
    #[must_use]
    pub fn gpu(&self) -> &[f32] {
        &self.gpu.data
    }
    /// VRAM history.
    #[must_use]
    pub fn vram(&self) -> &[f32] {
        &self.vram.data
    }

    #[must_use]
    pub fn cpu_stats(&self) -> (f32, f32) {
        (self.cpu.average(), self.cpu.peak())
    }

    #[must_use]
    pub fn ram_stats(&self) -> (f32, f32) {
        (self.ram.average(), self.ram.peak())
    }

    #[must_use]
    pub fn gpu_stats(&self) -> (f32, f32) {
        (self.gpu.average(), self.gpu.peak())
    }

    #[must_use]
    pub fn vram_stats(&self) -> (f32, f32) {
        (self.vram.average(), self.vram.peak())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_gpu_does_not_create_fake_zero_history() {
        let mut history = History::new(10);
        let mut snapshot = HardwareSnapshot::demo();
        snapshot.gpus.clear();
        history.push(&snapshot);
        assert!(history.gpu().is_empty());
        assert!(history.vram().is_empty());
    }

    #[test]
    fn resize_preserves_newest_samples() {
        let mut history = History::new(4);
        let mut snapshot = HardwareSnapshot::demo();
        for value in [10.0, 20.0, 30.0, 40.0] {
            snapshot.cpu.utilization_percent = value;
            history.push(&snapshot);
        }
        history.resize(2);
        assert_eq!(history.capacity(), 2);
        assert_eq!(history.cpu(), &[30.0, 40.0]);
    }
}
