//! OCI report reference selected from annotations on the root descriptor.
use std::collections::BTreeMap;

pub fn report_reference(annotations: &BTreeMap<String, String>) -> &str {
    annotations
        .get("io.containerd.image.name")
        .filter(|value| !value.is_empty())
        .or_else(|| annotations.get("org.opencontainers.image.ref.name"))
        .map_or("", String::as_str)
}
