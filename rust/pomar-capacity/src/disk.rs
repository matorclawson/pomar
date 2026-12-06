//! Pre-reservation allowance from a single disk observation.
use crate::DiskLimit;

impl DiskLimit {
    /// Normalize an injected host setting in the same way as DiskLimit.Validated.
    pub fn from_setting(percent: i64, source: &str) -> Self {
        if !(1..=99).contains(&percent) {
            return Self {
                percent: 85,
                source: "built-in default".into(),
            };
        }
        Self {
            percent: percent as u8,
            source: if source.is_empty() {
                "explicit host setting"
            } else {
                source
            }
            .into(),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct DiskAllowance {
    pub allowance_bytes: i64,
    pub floor_bytes: i64,
    pub fill_limit: DiskLimit,
}

impl DiskAllowance {
    /// A negative allowance records an observed fill above the limit.
    /// Invalid counters produce no observation.
    pub fn from_observation(
        used: i64,
        available: i64,
        shared: bool,
        percent: i64,
        source: &str,
    ) -> Option<Self> {
        if used < 0 || available < 0 {
            return None;
        }
        let total = used.checked_add(available)?;
        let fill_limit = DiskLimit::from_setting(percent, source);
        let floor_bytes = if shared {
            let max_used = i128::from(total) * i128::from(fill_limit.percent) / 100;
            total - max_used as i64
        } else {
            0
        };
        Some(Self {
            allowance_bytes: available - floor_bytes,
            floor_bytes,
            fill_limit,
        })
    }
}
