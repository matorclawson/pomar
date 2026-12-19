//! Host capacity after the system reserve and an optional owner-supplied budget.
use std::{error::Error, fmt};

const RESERVED_CPUS: i64 = 2;
const GIB: i64 = 1 << 30;
const RESERVED_MEMORY: i64 = 8 * GIB;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Host {
    pub cpu_slots: i64,
    pub memory_bytes: i64,
    pub budget: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum BudgetError {
    NonPositive { cpu: i64, memory: i64 },
    ExceedsHost { cpu: i64, memory: i64, host: Host },
}

impl BudgetError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NonPositive { .. } => "budget_nonpositive",
            Self::ExceedsHost { .. } => "budget_exceeds_host",
        }
    }
}

impl fmt::Display for BudgetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonPositive { cpu, memory } =>
                write!(f, "capacity: a budget needs vCPUs and memory ({cpu}, {memory})"),
            Self::ExceedsHost { cpu, memory, host } => write!(
                f, "capacity: a budget of {cpu} vCPU and {:.1} GiB exceeds the host after the reserve ({} vCPU, {:.1} GiB)",
                *memory as f64 / GIB as f64, host.cpu_slots, host.memory_bytes as f64 / GIB as f64
            ),
        }
    }
}

impl Error for BudgetError {}

impl Host {
    pub fn with_budget(self, cpu: i64, memory: i64) -> Result<Self, BudgetError> {
        if cpu < 1 || memory < 1 {
            return Err(BudgetError::NonPositive { cpu, memory });
        }
        if cpu > self.cpu_slots || memory > self.memory_bytes {
            return Err(BudgetError::ExceedsHost {
                cpu,
                memory,
                host: self,
            });
        }
        Ok(Self {
            cpu_slots: cpu,
            memory_bytes: memory,
            budget: true,
        })
    }
}

impl Host {
    /// Use at the admission boundary. Invalid observations cannot grant capacity.
    pub fn from_hardware(cpus: i64, memory: i64) -> Self {
        Self {
            cpu_slots: cpus.saturating_sub(RESERVED_CPUS).max(0),
            memory_bytes: memory.saturating_sub(RESERVED_MEMORY).max(0),
            budget: false,
        }
    }
}
#[test]
fn invalid_observations_never_grant_capacity() {
    for n in [i64::MIN, i64::MIN + 1, -1, 0] {
        assert!(Host::from_hardware(n, i64::MAX).with_budget(1, 1).is_err());
        assert!(Host::from_hardware(i64::MAX, n).with_budget(1, 1).is_err());
    }
    assert!(Host::from_hardware(3, RESERVED_MEMORY + 1)
        .with_budget(1, 1)
        .is_ok());
}
