//! Decoder selection for an OCI manifest's layer descriptors.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerEncoding {
    Tar,
    Gzip,
}

pub fn layer_encoding(media_type: &str) -> Option<LayerEncoding> {
    match media_type {
        "application/vnd.oci.image.layer.v1.tar"
        | "application/vnd.docker.image.rootfs.diff.tar" => Some(LayerEncoding::Tar),
        "application/vnd.oci.image.layer.v1.tar+gzip"
        | "application/vnd.docker.image.rootfs.diff.tar.gzip" => Some(LayerEncoding::Gzip),
        _ => None,
    }
}
