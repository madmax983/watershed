//! The flow rule: one linear rule, no terrain, no travel time.

/// Converts rain and inflow to discharge, and discharge to stage.
///
/// All arithmetic saturates. Water is synthetic, so the rule is simple.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlowRule {
    /// Litres per second that one millimetre of rain adds.
    pub rain_gain_lps_per_mm: u32,
    /// Stage when discharge is zero.
    pub base_stage_cm: u32,
    /// Centimetres of stage for each 100 litres per second.
    pub cm_per_100_lps: u32,
}

impl Default for FlowRule {
    fn default() -> Self {
        Self {
            rain_gain_lps_per_mm: 40,
            base_stage_cm: 20,
            cm_per_100_lps: 5,
        }
    }
}

impl FlowRule {
    /// Discharge out of a station: all inflow plus local rain.
    #[must_use]
    pub fn discharge(&self, inflow_lps: &[u32], rain_mm: u32) -> u32 {
        inflow_lps.iter().fold(
            rain_mm.saturating_mul(self.rain_gain_lps_per_mm),
            |acc, q| acc.saturating_add(*q),
        )
    }

    /// Stage at a station for a discharge.
    #[must_use]
    pub fn stage_cm(&self, discharge_lps: u32) -> u32 {
        let rise = u64::from(discharge_lps) * u64::from(self.cm_per_100_lps) / 100;
        let stage = u64::from(self.base_stage_cm).saturating_add(rise);
        u32::try_from(stage).unwrap_or(u32::MAX)
    }
}
