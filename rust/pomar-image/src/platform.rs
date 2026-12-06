//! OCI index descriptor roles and image config platform reporting.

pub struct Platform<'a> {
    pub os: &'a str,
    pub architecture: &'a str,
    pub variant: &'a str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlatformRole {
    Image,
    Attestation,
    Unsupported,
}

/// Describes how to handle the descriptor during traversal. A role by itself
/// says nothing about the integrity of the referenced manifest or blobs.
pub fn classify_platform(platform: Option<&Platform<'_>>) -> PlatformRole {
    let Some(p) = platform else {
        return PlatformRole::Unsupported;
    };
    match (p.os, p.architecture, p.variant) {
        ("linux", "arm64", "" | "v8") => PlatformRole::Image,
        ("unknown", "unknown", _) => PlatformRole::Attestation,
        _ => PlatformRole::Unsupported,
    }
}

/// Formats the OCI index walker's error for a rejected platform descriptor.
pub fn unsupported_platform_error(platform: Option<&Platform<'_>>) -> String {
    let name = platform.map_or_else(|| String::from("none stated"), platform_name);
    format!("ocilayout: a manifest for another platform ({name}) is in the layout; only linux/arm64 is loaded")
}

fn platform_name(p: &Platform<'_>) -> String {
    if p.variant.is_empty() {
        format!("{}/{}", p.os, p.architecture)
    } else {
        format!("{}/{}/{}", p.os, p.architecture, p.variant)
    }
}

/// Returns the image config's report string and any platform refusal.
pub fn config_platform(platform: &Platform<'_>) -> (String, Option<String>) {
    let name = platform_name(platform);
    let refusal = (classify_platform(Some(platform)) != PlatformRole::Image)
        .then(|| format!("the config's platform is {name}, not linux/arm64"));
    (name, refusal)
}
