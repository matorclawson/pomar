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
    /// Mirrors HostFrom on the supported 64-bit Go targets, including its
    /// signed subtraction before clamping. Inputs are observed hardware counts.
    pub fn from_hardware(logical_cpus: i64, memory_bytes: i64) -> Self {
        Self {
            cpu_slots: logical_cpus.wrapping_sub(RESERVED_CPUS).max(0),
            memory_bytes: memory_bytes.wrapping_sub(RESERVED_MEMORY).max(0),
            budget: false,
        }
    }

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
