//! Dispatch on the media type of the root descriptor in index.json.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RootKind {
    Manifest,
    Index,
}

/// Selects the traversal path. The walker still verifies each referenced blob.
pub fn root_kind(media_type: &str) -> Option<RootKind> {
    match media_type {
        "application/vnd.oci.image.manifest.v1+json"
        | "application/vnd.docker.distribution.manifest.v2+json" => Some(RootKind::Manifest),
        "application/vnd.oci.image.index.v1+json"
        | "application/vnd.docker.distribution.manifest.list.v2+json" => Some(RootKind::Index),
        _ => None,
    }
}
