//! Structural check on the image config before layer traversal.

/// Whether each manifest layer has a corresponding config diff ID.
/// The walker checks the actual digest while reading each layer.
pub fn valid_layer_list(rootfs_type: &str, diff_id_count: usize, layer_count: usize) -> bool {
    rootfs_type == "layers" && diff_id_count == layer_count
}
