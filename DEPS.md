# Rust contract adapter

The adapter uses serde_json to read the portable request format. The terminal
frame codec (`rust/pomar-frame`) uses it only to read contract fixtures in its tests. The workspace lockfile records the crates.io source and checksum for each package, including optional dependencies.

| Crate | Version | License | Purpose |
| --- | --- | --- | --- |
| itoa | 1.0.19 | MIT OR Apache-2.0 | Fast integer primitive to string conversion |
| memchr | 2.8.3 | Unlicense OR MIT | Byte searching |
| proc-macro2 | 1.0.107 | MIT OR Apache-2.0 | A substitute implementation of the compiler's `proc_macro` API to decouple token-based libraries from the procedural macro use case. |
| quote | 1.0.47 | MIT OR Apache-2.0 | Quasi-quoting macro quote!(...) |
| ryu | 1.0.23 | Apache-2.0 OR BSL-1.0 | Fast floating point to string conversion |
| serde | 1.0.229 | MIT OR Apache-2.0 | A generic serialization/deserialization framework |
| serde_core | 1.0.229 | MIT OR Apache-2.0 | Serde traits only, with no support for derive -- use the `serde` crate instead |
| serde_derive | 1.0.229 | MIT OR Apache-2.0 | Macros 1.1 implementation of #[derive(Serialize, Deserialize)] |
| serde_json | 1.0.140 | MIT OR Apache-2.0 | A JSON serialization file format |
| syn | 3.0.10 | MIT OR Apache-2.0 | Parser for Rust source code |
| unicode-ident | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 | Determine whether characters have the XID_Start or XID_Continue properties according to Unicode Standard Annex #31 |
