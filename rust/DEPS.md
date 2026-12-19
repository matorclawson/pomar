# Dependencies

Cargo.lock pins the Rust dependency graph and registry checksums. Inspect the graph with `cargo +1.91.1 tree --locked --workspace`. The seat owner uses sha2 for digests, serde_json for profile and receipt data, and libc for Unix operations. Module downloads use ureq, rustls with ring and webpki roots. Building ring requires a native compiler. The Swift dependencies are pinned in host/Package.resolved. The Linux launcher uses the Rust standard library and rust-lld.
