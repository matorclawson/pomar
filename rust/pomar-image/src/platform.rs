//! Classification of the platform declared by an OCI index descriptor.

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
    let name = match platform {
        None => String::from("none stated"),
        Some(p) if p.variant.is_empty() => format!("{}/{}", p.os, p.architecture),
        Some(p) => format!("{}/{}/{}", p.os, p.architecture, p.variant),
    };
    format!("ocilayout: a manifest for another platform ({name}) is in the layout; only linux/arm64 is loaded")
}
