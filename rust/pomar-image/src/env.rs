//! Redacted environment evidence for an OCI image config.

const NAME_MARKERS: &[&str] = &[
    "TOKEN",
    "SECRET",
    "PASSWORD",
    "PASSWD",
    "APIKEY",
    "API_KEY",
    "ACCESSKEY",
    "ACCESS_KEY",
    "PRIVATEKEY",
    "PRIVATE_KEY",
    "CREDENTIAL",
    "AUTH",
];
const VALUE_PREFIXES: &[&str] = &[
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "github_pat_",
    "npm_",
    "glpat-",
    "xoxa-",
    "xoxb-",
    "xoxp-",
    "xoxr-",
    "xoxs-",
    "AKIA",
    "ASIA",
    "sk-",
];

fn sensitive_name(name: &str) -> bool {
    // Go's case-insensitive ASCII pattern also matches these two Unicode
    // simple-fold equivalents of ASCII letters.
    let folded: String = name
        .chars()
        .map(|c| match c {
            'K' => 'K',
            'ſ' => 'S',
            c => c.to_ascii_uppercase(),
        })
        .collect();
    NAME_MARKERS.iter().any(|&marker| folded.contains(marker))
}

pub struct EnvReport {
    pub env: Vec<String>,
    pub refusals: Vec<String>,
}

/// Collect config entries and refusal reasons in their original order.
pub fn config_env(entries: &[String]) -> EnvReport {
    let mut report = EnvReport {
        env: Vec::with_capacity(entries.len()),
        refusals: Vec::new(),
    };
    for entry in entries {
        let (name, value) = entry.split_once('=').unwrap_or((entry.as_str(), ""));
        if sensitive_name(name)
            || VALUE_PREFIXES
                .iter()
                .any(|&prefix| value.starts_with(prefix))
        {
            report.env.push(format!("{name}=<refused>"));
            report.refusals.push(format!(
                "the config's Env has {name}, which looks like a credential"
            ));
        } else {
            report.env.push(entry.clone());
        }
    }
    report
}
