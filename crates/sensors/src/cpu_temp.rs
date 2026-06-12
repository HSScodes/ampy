//! CPU temperature provider backed by the clean WDM driver.
//!
//! Decodes Intel digital thermal sensors read via the whitelisted MSR IOCTLs:
//! - `IA32_TEMPERATURE_TARGET` (0x1A2) bits 23:16 give TjMax (junction max, °C).
//! - `IA32_PACKAGE_THERM_STATUS` (0x1B1) bits 22:16 give the package readout digital
//!   delta below TjMax; package temperature = TjMax - delta.
//! - AMD `THM_TCON_CUR_TMP` (SMN 0x0005_9800) bits 31:21 report Tctl in 0.125 °C
//!   units; bit 19 selects the range with a -49 °C adjustment.
//!
//! If the driver is unavailable (not installed / not elevated) the provider
//! contributes nothing and `cpu_temp_c` stays `None`, matching the Python fallback.
//!
use crate::provider::HardwareProvider;
use crate::HardwareSnapshot;
use ampy_driver_client::protocol::{
    CAP_AMD_TCTL, CAP_INTEL_MSR, MSR_IA32_PACKAGE_THERM_STATUS, MSR_IA32_TEMPERATURE_TARGET,
    PROTOCOL_VERSION,
};
use ampy_driver_client::DriverClient;

#[derive(Debug, Clone, Copy)]
enum TempSource {
    Intel,
    Amd,
}

/// Reads CPU package temperature through the driver, if present.
pub struct DriverTempProvider {
    client: Option<DriverClient>,
    source: Option<TempSource>,
    tjmax: Option<f32>,
}

impl std::fmt::Debug for DriverTempProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DriverTempProvider")
            .field("connected", &self.client.is_some())
            .field("source", &self.source)
            .field("tjmax", &self.tjmax)
            .finish()
    }
}

impl Default for DriverTempProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl DriverTempProvider {
    /// Attempts to connect to the driver. Failure is non-fatal.
    #[must_use]
    pub fn new() -> Self {
        let client = DriverClient::connect()
            .map_err(|e| log::debug!("temperature driver unavailable: {e}"))
            .ok();
        let source = client
            .as_ref()
            .and_then(|client| client.query().ok())
            .filter(|query| query.version == PROTOCOL_VERSION)
            .and_then(|query| {
                if query.flags & CAP_AMD_TCTL != 0 {
                    Some(TempSource::Amd)
                } else if query.flags & CAP_INTEL_MSR != 0 {
                    Some(TempSource::Intel)
                } else {
                    None
                }
            });
        Self {
            client,
            source,
            tjmax: None,
        }
    }

    /// Reads TjMax once (bits 23:16 of `IA32_TEMPERATURE_TARGET`), caching it.
    fn tjmax(&mut self) -> Option<f32> {
        if let Some(t) = self.tjmax {
            return Some(t);
        }
        let client = self.client.as_ref()?;
        let raw = client.read_msr(MSR_IA32_TEMPERATURE_TARGET, 0).ok()?;
        let tjmax = ((raw >> 16) & 0xFF) as f32;
        // Sanity-bound: real TjMax values are ~85..=110 °C.
        if (60.0..=120.0).contains(&tjmax) {
            self.tjmax = Some(tjmax);
            Some(tjmax)
        } else {
            // Fall back to the common default if the field looks wrong.
            self.tjmax = Some(100.0);
            Some(100.0)
        }
    }

    fn read_package_temp(&mut self) -> Option<f32> {
        let tjmax = self.tjmax()?;
        let client = self.client.as_ref()?;
        let raw = client.read_msr(MSR_IA32_PACKAGE_THERM_STATUS, 0).ok()?;
        // Bit 31 = valid; bits 22:16 = digital readout (delta below TjMax).
        if raw & (1 << 31) == 0 {
            return None;
        }
        let delta = ((raw >> 16) & 0x7F) as f32;
        let temp = tjmax - delta;
        (20.0..=120.0).contains(&temp).then_some(temp)
    }

    fn read_amd_tctl(&self) -> Option<f32> {
        let raw = self.client.as_ref()?.read_amd_tctl().ok()?;
        decode_amd_tctl(raw)
    }
}

impl HardwareProvider for DriverTempProvider {
    fn name(&self) -> &str {
        "cpu-temp-driver"
    }

    fn poll(&mut self, snapshot: &mut HardwareSnapshot) {
        let temp = match self.source {
            Some(TempSource::Intel) => self.read_package_temp(),
            Some(TempSource::Amd) => self.read_amd_tctl(),
            None => None,
        };
        if let Some(t) = temp {
            snapshot.cpu.temperature_c = Some(t);
            snapshot.cpu.temperature_health.mark_available(self.name());
        }
    }
}

/// Decodes AMD `THM_TCON_CUR_TMP` into Tctl degrees Celsius.
fn decode_amd_tctl(raw: u32) -> Option<f32> {
    const CUR_TEMP_RANGE_SEL: u32 = 1 << 19;
    const CUR_TEMP_SHIFT: u32 = 21;

    let mut temp = (raw >> CUR_TEMP_SHIFT) as f32 * 0.125;
    if raw & CUR_TEMP_RANGE_SEL != 0 {
        temp -= 49.0;
    }
    (-40.0..=150.0).contains(&temp).then_some(temp)
}

#[cfg(test)]
mod tests {
    use super::decode_amd_tctl;

    #[test]
    fn decodes_amd_tctl_eighth_degree_units() {
        assert_eq!(decode_amd_tctl((52 * 8) << 21), Some(52.0));
        assert_eq!(decode_amd_tctl(417 << 21), Some(52.125));
    }

    #[test]
    fn decodes_amd_tctl_extended_range() {
        let raw = ((80 * 8) << 21) | (1 << 19);
        assert_eq!(decode_amd_tctl(raw), Some(31.0));
    }

    #[test]
    fn rejects_implausible_amd_tctl() {
        assert_eq!(decode_amd_tctl((200 * 8) << 21), None);
    }
}
