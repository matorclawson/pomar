//! Offline validation from projectax.MakePlan. This module never dispatches.
pub struct Project<'a> {
    pub schema: &'a str,
    pub target: &'a str,
    pub class: &'a str,
    pub mirror: &'a str,
    pub reference: &'a str,
    pub sha: &'a str,
}

pub struct Plan {
    pub issues: Vec<&'static str>,
    pub argv: Option<Vec<String>>,
}

fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id.as_bytes()[0].is_ascii_alphanumeric()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

impl Project<'_> {
    pub fn plan(&self, command: &[String], id: &str, socket: &str) -> Plan {
        let mut issues = Vec::new();
        if self.schema != "pomar.project/v1" {
            issues.push("schema_unsupported");
        }
        if self.target != "linux/arm64" {
            issues.push("target_unavailable");
        }
        if !valid_id(self.class) {
            issues.push("class_required");
        }
        if !valid_id(self.mirror) {
            issues.push("mirror_required");
        }
        if self.reference.is_empty()
            || self.reference.len() > 1024
            || self.reference.contains(['\0', '\r', '\n'])
        {
            issues.push("ref_required");
        }
        if self.sha.len() != 40
            || !self
                .sha
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            issues.push("source_pin_required");
        }
        if command.first().is_none_or(|s| s.is_empty()) {
            issues.push("task_missing");
        }
        for arg in command {
            if arg.contains('\0') {
                issues.push("invalid_argument");
            }
        }
        if !valid_id(id) {
            issues.push("operation_id_required");
        }
        if !socket.starts_with('/') || socket.contains(['\0', '\r', '\n']) {
            issues.push("socket_required");
        }
        let argv = issues.is_empty().then(|| {
            let mut args: Vec<_> = [
                "attempt",
                "start",
                "-socket",
                socket,
                "-id",
                id,
                "-class",
                self.class,
                "-mirror",
                self.mirror,
                "-ref",
                self.reference,
                "-sha",
                self.sha,
                "--",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect();
            args.extend_from_slice(command);
            args
        });
        Plan { issues, argv }
    }
}
