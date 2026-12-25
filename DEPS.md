# Pomar dependency inventory

Generated with `python3 -B tools/attribution.py --write`. Review license changes first.
Includes workspace, transitive, build and target-specific entries. A lock entry alone does not prove linkage.

## Input SHA-256

- `rust/Cargo.lock`  `938119eda93585d1791acb670be16a9954beefcddb6a3561fe86326441662db8`
- `host/Package.resolved`  `08e114af14977e697e63ba4dfb000d779d5d0f94613923ad2fa156c5f32c03c9`
- `CARGO-LICENSES.tsv`  `d3f9a66fa6192ac0152fe273896c72c1496de70c6ad63056b716aeec145a3615`
- `SWIFTPM-LICENSES.tsv`  `226a516f69b2b39413c89cc1c35dd21067a8c4a638b9b785c377d55fe42d4ed6`

## Cargo (65 packages)

| Package | Version | License reference | Archive SHA-256 or local path |
|---|---|---|---|
| [base64](https://docs.rs/crate/base64/0.23.1/source/) | 0.23.1 | MIT OR Apache-2.0 | `ac07cdecf99051d9a5238b80f35af32cdeba5b336e55d957b318b50137e18da5` |
| [block-buffer](https://docs.rs/crate/block-buffer/0.10.4/source/) | 0.10.4 | MIT OR Apache-2.0 | `3078c7629b62d3f0439517fa394996acacc5cbc91c5a20d8c658e77abd503a71` |
| [bytes](https://docs.rs/crate/bytes/1.12.2/source/) | 1.12.2 | MIT | `776dfebd015e2d8732c684a2c71003674ccb49457b539b9e82151ba38e96dd7c` |
| [cc](https://docs.rs/crate/cc/1.14.0/source/) | 1.14.0 | MIT OR Apache-2.0 | `e2c83b047f9bcb5587644e37662f4d130495e397921920a78a9f7508bb9f9fc9` |
| [cfg-if](https://docs.rs/crate/cfg-if/1.0.5/source/) | 1.0.5 | MIT OR Apache-2.0 | `4e7648175b45a9a48536d676f68d918270699102aa8dab5496df06904c914600` |
| [cpufeatures](https://docs.rs/crate/cpufeatures/0.2.17/source/) | 0.2.17 | MIT OR Apache-2.0 | `59ed5838eebb26a2bb2e58f6d5b5316989ae9d08bab10e0e6d103e656d1b0280` |
| [crypto-common](https://docs.rs/crate/crypto-common/0.1.7/source/) | 0.1.7 | MIT OR Apache-2.0 | `78c8292055d1c1df0cce5d180393dc8cce0abec0a7102adb6c7b1eef6016d60a` |
| [digest](https://docs.rs/crate/digest/0.10.7/source/) | 0.10.7 | MIT OR Apache-2.0 | `9ed9a281f7bc9b7576e61468ba615a66a5c8cfdff42420a70aa82701a3b1e292` |
| [find-msvc-tools](https://docs.rs/crate/find-msvc-tools/0.1.18/source/) | 0.1.18 | MIT OR Apache-2.0 | `4bdf85a5bc8b49a7a104626cda0d7687a65acf630529b5486b88f92a0d1160c1` |
| [generic-array](https://docs.rs/crate/generic-array/0.14.7/source/) | 0.14.7 | MIT | `85649ca51fd72272d7821adaf274ad91c288277713d9c18820d8499a7ff69e9a` |
| [getrandom](https://docs.rs/crate/getrandom/0.2.17/source/) | 0.2.17 | MIT OR Apache-2.0 | `ff2abc00be7fca6ebc474524697ae276ad847ad0a6b3faa4bcb027e9a4614ad0` |
| [http](https://docs.rs/crate/http/1.6.0/source/) | 1.6.0 | MIT OR Apache-2.0 | `a07dc2d082802d1782faa5b3c8ac252f3a4fc89f51e76c3f37dc2d1a5b857c05` |
| [httparse](https://docs.rs/crate/httparse/1.10.1/source/) | 1.10.1 | MIT OR Apache-2.0 | `6dbf3de79e51f3d586ab4cb9d5c3e2c14aa28ed23d180cf89b4df0454a69cc87` |
| [itoa](https://docs.rs/crate/itoa/1.0.19/source/) | 1.0.19 | MIT OR Apache-2.0 | `3bd1574e617a9a6c1f8f8181bd7e841e1f20e4277607ef28945765188d6284d4` |
| [libc](https://docs.rs/crate/libc/0.2.191/source/) | 0.2.191 | MIT OR Apache-2.0 | `65cd87c9a6d60536580b316ad985726104730a5151c99845f2490428ef91240a` |
| [log](https://docs.rs/crate/log/0.4.35/source/) | 0.4.35 | MIT OR Apache-2.0 | `5d15f86d12da44cd8d4ec3c73984537eb7f4cadcb9776a575a0a8a05ca11005c` |
| [memchr](https://docs.rs/crate/memchr/2.8.3/source/) | 2.8.3 | MIT OR Unlicense | `cf8baf1c55e62ffcace7a9f06f4bd9cd3f0c4beb022d3b367256b91b87513d98` |
| [once_cell](https://docs.rs/crate/once_cell/1.21.4/source/) | 1.21.4 | MIT OR Apache-2.0 | `9f7c3e4beb33f85d45ae3e3a1792185706c8e16d043238c593331cc7cd313b50` |
| [percent-encoding](https://docs.rs/crate/percent-encoding/2.3.2/source/) | 2.3.2 | MIT OR Apache-2.0 | `9b4f627cb1b25917193a259e49bdad08f671f8d9708acfd5fe0a8c1455d87220` |
| [pomar-capacity](rust/pomar-capacity/Cargo.toml) | 0.1.0 | MIT (workspace) | `rust/pomar-capacity` |
| [pomar-cli](rust/pomar-cli/Cargo.toml) | 0.1.0-rc.3 | MIT (workspace) | `rust/pomar-cli` |
| [pomar-contract](rust/pomar-contract/Cargo.toml) | 0.1.0 | MIT (workspace) | `rust/pomar-contract` |
| [pomar-frame](rust/pomar-frame/Cargo.toml) | 0.1.0 | MIT (workspace) | `rust/pomar-frame` |
| [pomar-guest](rust/pomar-guest/Cargo.toml) | 0.1.0 | MIT (workspace) | `rust/pomar-guest` |
| [pomar-guest-pty](rust/pomar-guest-pty/Cargo.toml) | 0.1.0 | MIT (workspace) | `rust/pomar-guest-pty` |
| [pomar-image](rust/pomar-image/Cargo.toml) | 0.1.0 | MIT (workspace) | `rust/pomar-image` |
| [pomar-local](rust/pomar-local/Cargo.toml) | 0.1.0 | MIT (workspace) | `rust/pomar-local` |
| [pomar-pump](rust/pomar-pump/Cargo.toml) | 0.1.0 | MIT (workspace) | `rust/pomar-pump` |
| [pomar-session](rust/pomar-session/Cargo.toml) | 0.1.0 | MIT (workspace) | `rust/pomar-session` |
| [pomar-termstate](rust/pomar-termstate/Cargo.toml) | 0.1.0 | MIT (workspace) | `rust/pomar-termstate` |
| [proc-macro2](https://docs.rs/crate/proc-macro2/1.0.107/source/) | 1.0.107 | MIT OR Apache-2.0 | `985e7ec9bb745e6ce6535b544d84d6cd6f7ad8bd711c398938ae983b91a766d9` |
| [quote](https://docs.rs/crate/quote/1.0.47/source/) | 1.0.47 | MIT OR Apache-2.0 | `1fbf4db142a473a8d80c26bbf18454ed458bf8d26c8219c331daecfdbd079001` |
| [ring](https://docs.rs/crate/ring/0.17.14/source/) | 0.17.14 | Composite, see LICENSE including bundled code | `a4689e6c2294d81e88dc6261c768b63bc4fcdb852be6d1352498b114f61383b7` |
| [rustls](https://docs.rs/crate/rustls/0.23.49/source/) | 0.23.49 | Apache-2.0 OR ISC OR MIT | `4f50569e424c72a5b49c9f321ca3ecde65f8eb362d4e4c97d651575eb6bec11f` |
| [rustls-pki-types](https://docs.rs/crate/rustls-pki-types/1.16.0/source/) | 1.16.0 | MIT OR Apache-2.0 | `102f35f7de7b06d8c61f1cff6592f5253e0dea431c74867aad5dfd70f44663fb` |
| [rustls-webpki](https://docs.rs/crate/rustls-webpki/0.103.17/source/) | 0.103.17 | ISC | `e3a0760a887c14823fca5a1c970b01d47c328c696c0c64829d1df50e8f853fd5` |
| [ryu](https://docs.rs/crate/ryu/1.0.23/source/) | 1.0.23 | Apache-2.0 OR BSL-1.0 | `9774ba4a74de5f7b1c1451ed6cd5285a32eddb5cccb8cc655a4e50009e06477f` |
| [serde](https://docs.rs/crate/serde/1.0.229/source/) | 1.0.229 | MIT OR Apache-2.0 | `4148590afebada386688f18773da617792bf2ef03ffc1e4cbd2b1d45b023e0ba` |
| [serde_core](https://docs.rs/crate/serde_core/1.0.229/source/) | 1.0.229 | MIT OR Apache-2.0 | `67dca2c9c51e58a4791a4b1ed58308b39c64224d349a935ab5039aa360942a48` |
| [serde_derive](https://docs.rs/crate/serde_derive/1.0.229/source/) | 1.0.229 | MIT OR Apache-2.0 | `e7a5d71263a5a7d47b41f6b3f06ba276f10cc18b0931f1799f710578e2309348` |
| [serde_json](https://docs.rs/crate/serde_json/1.0.140/source/) | 1.0.140 | MIT OR Apache-2.0 | `20068b6e96dc6c9bd23e01df8827e6c7e1f2fddd43c21810382803c136b99373` |
| [sha2](https://docs.rs/crate/sha2/0.10.9/source/) | 0.10.9 | MIT OR Apache-2.0 | `a7507d819769d01a365ab707794a4084392c824f54a7a6a7862f8c3d0892b283` |
| [shlex](https://docs.rs/crate/shlex/2.0.1/source/) | 2.0.1 | MIT OR Apache-2.0 | `f8fadd59c855ef2080decdef8ff161eb6661b86933c9d82e5ba29dc602a55aba` |
| [subtle](https://docs.rs/crate/subtle/2.6.1/source/) | 2.6.1 | BSD-3-Clause | `13c2bddecc57b384dee18652358fb23172facb8a2c51ccc10d74c157bdea3292` |
| [syn](https://docs.rs/crate/syn/3.0.10/source/) | 3.0.10 | MIT OR Apache-2.0 | `4ae9ccbea3a7b0b09443036490c8f34a8b1b760fd345e5c0dae0aac718faea79` |
| [typenum](https://docs.rs/crate/typenum/1.20.1/source/) | 1.20.1 | MIT OR Apache-2.0 | `b6f5e870be6c3b371b77fe0ee0bafb859fa4964b4404c27de1d380043c4dda20` |
| [unicode-ident](https://docs.rs/crate/unicode-ident/1.0.27/source/) | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 | `a2c754d6c33795a1c324727428e5a7dedb5b06195f9890bdbcba760d3e246563` |
| [untrusted](https://docs.rs/crate/untrusted/0.9.0/source/) | 0.9.0 | ISC | `8ecb6da28b8a351d773b68d5825ac39017e680750f980f3a1a85cd8dd28a47c1` |
| [ureq](https://docs.rs/crate/ureq/3.6.0/source/) | 3.6.0 | MIT OR Apache-2.0 | `d14ef2a0a9a4a8ae4425f87bf7e33a29dcbb7ccfa382d5becaae62dca7e588a4` |
| [ureq-proto](https://docs.rs/crate/ureq-proto/0.7.2/source/) | 0.7.2 | MIT OR Apache-2.0 | `cab9375d563e483ef4fa1268fbd7c0fefc0e39598920872e1e7eff4f05210b57` |
| [utf8-zero](https://docs.rs/crate/utf8-zero/0.8.1/source/) | 0.8.1 | MIT OR Apache-2.0 | `b8c0a043c9540bae7c578c88f91dda8bd82e59ae27c21baca69c8b191aaf5a6e` |
| [version_check](https://docs.rs/crate/version_check/0.9.5/source/) | 0.9.5 | MIT OR Apache-2.0 | `0b928f33d975fc6ad9f86c8f283853ad26bdd5b10b7f1542aa2fa15e2289105a` |
| [wasi](https://docs.rs/crate/wasi/0.11.1+wasi-snapshot-preview1/source/) | 0.11.1+wasi-snapshot-preview1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | `ccf3ec651a847eb01de73ccad15eb7d99f80485de043efb2f370cd654f4ea44b` |
| [webpki-roots](https://docs.rs/crate/webpki-roots/1.0.12/source/) | 1.0.12 | CDLA-Permissive-2.0 | `7265c9301c16a8711c992c2d8da90ee77ef54b1ed51482d6dfeb00dc756b1297` |
| [windows-sys](https://docs.rs/crate/windows-sys/0.52.0/source/) | 0.52.0 | MIT OR Apache-2.0 | `282be5f36a8ce781fad8c8ae18fa3f9beff57ec1b52cb3de0789201425d9a33d` |
| [windows-targets](https://docs.rs/crate/windows-targets/0.52.6/source/) | 0.52.6 | MIT OR Apache-2.0 | `9b724f72796e036ab90c1021d4780d4d3d648aca59e491e6b98e725b84e99973` |
| [windows_aarch64_gnullvm](https://docs.rs/crate/windows_aarch64_gnullvm/0.52.6/source/) | 0.52.6 | MIT OR Apache-2.0 | `32a4622180e7a0ec044bb555404c800bc9fd9ec262ec147edd5989ccd0c02cd3` |
| [windows_aarch64_msvc](https://docs.rs/crate/windows_aarch64_msvc/0.52.6/source/) | 0.52.6 | MIT OR Apache-2.0 | `09ec2a7bb152e2252b53fa7803150007879548bc709c039df7627cabbd05d469` |
| [windows_i686_gnu](https://docs.rs/crate/windows_i686_gnu/0.52.6/source/) | 0.52.6 | MIT OR Apache-2.0 | `8e9b5ad5ab802e97eb8e295ac6720e509ee4c243f69d781394014ebfe8bbfa0b` |
| [windows_i686_gnullvm](https://docs.rs/crate/windows_i686_gnullvm/0.52.6/source/) | 0.52.6 | MIT OR Apache-2.0 | `0eee52d38c090b3caa76c563b86c3a4bd71ef1a819287c19d586d7334ae8ed66` |
| [windows_i686_msvc](https://docs.rs/crate/windows_i686_msvc/0.52.6/source/) | 0.52.6 | MIT OR Apache-2.0 | `240948bc05c5e7c6dabba28bf89d89ffce3e303022809e73deaefe4f6ec56c66` |
| [windows_x86_64_gnu](https://docs.rs/crate/windows_x86_64_gnu/0.52.6/source/) | 0.52.6 | MIT OR Apache-2.0 | `147a5c80aabfbf0c7d901cb5895d1de30ef2907eb21fbbab29ca94c5b08b1a78` |
| [windows_x86_64_gnullvm](https://docs.rs/crate/windows_x86_64_gnullvm/0.52.6/source/) | 0.52.6 | MIT OR Apache-2.0 | `24d5b23dc417412679681396f2b49f3de8c1473deb516bd34410872eff51ed0d` |
| [windows_x86_64_msvc](https://docs.rs/crate/windows_x86_64_msvc/0.52.6/source/) | 0.52.6 | MIT OR Apache-2.0 | `589f6da84c646204747d1270a2a5661ea66ed1cced2631d546fdfb155959f9ec` |
| [zeroize](https://docs.rs/crate/zeroize/1.9.2/source/) | 1.9.2 | MIT OR Apache-2.0 | `85ccff8a4805aba1eaa4cd4afcd49f7557dd2cf5fd79ffc37f8959466effc5aa` |

## SwiftPM (29 pins)

| Package | Version | Root license | Revision |
|---|---|---|---|
| [async-http-client](https://github.com/swift-server/async-http-client) | 1.36.1 | [Apache-2.0](https://raw.githubusercontent.com/swift-server/async-http-client/f95c908967e98c68c5ce3fd61a7974e7e869e303/LICENSE.txt) | `f95c908967e98c68c5ce3fd61a7974e7e869e303` |
| [containerization](https://github.com/apple/containerization) | 0.45.0 | [Apache-2.0](https://raw.githubusercontent.com/apple/containerization/9eacc197d7c3663eb29cbab6d51244ede6d1cd7d/LICENSE) | `9eacc197d7c3663eb29cbab6d51244ede6d1cd7d` |
| [grpc-swift-2](https://github.com/grpc/grpc-swift-2) | 2.4.3 | [Apache-2.0](https://raw.githubusercontent.com/grpc/grpc-swift-2/ac33066eb6edb1a21a6ca172ea8184a9b06f3cc7/LICENSE) | `ac33066eb6edb1a21a6ca172ea8184a9b06f3cc7` |
| [grpc-swift-nio-transport](https://github.com/grpc/grpc-swift-nio-transport) | 2.10.0 | [Apache-2.0](https://raw.githubusercontent.com/grpc/grpc-swift-nio-transport/ff4420d7c33cc998a590b0761630d67f76bc291e/LICENSE) | `ff4420d7c33cc998a590b0761630d67f76bc291e` |
| [grpc-swift-protobuf](https://github.com/grpc/grpc-swift-protobuf) | 2.4.1 | [Apache-2.0](https://raw.githubusercontent.com/grpc/grpc-swift-protobuf/176c5a434fd76f6f479848d1a8f7d44967534168/LICENSE) | `176c5a434fd76f6f479848d1a8f7d44967534168` |
| [swift-algorithms](https://github.com/apple/swift-algorithms) | 1.2.1 | [Apache-2.0 (contains runtime library exception text)](https://raw.githubusercontent.com/apple/swift-algorithms/87e50f483c54e6efd60e885f7f5aa946cee68023/LICENSE.txt) | `87e50f483c54e6efd60e885f7f5aa946cee68023` |
| [swift-argument-parser](https://github.com/apple/swift-argument-parser) | 1.8.2 | [Apache-2.0 (contains runtime library exception text)](https://raw.githubusercontent.com/apple/swift-argument-parser/6a52f3251125d74daf04fcbd5e6f08a75d074382/LICENSE.txt) | `6a52f3251125d74daf04fcbd5e6f08a75d074382` |
| [swift-asn1](https://github.com/apple/swift-asn1) | 1.7.3 | [Apache-2.0](https://raw.githubusercontent.com/apple/swift-asn1/3b6410f7dee09eb33cdd26260c5fd47fda19b0e2/LICENSE.txt) | `3b6410f7dee09eb33cdd26260c5fd47fda19b0e2` |
| [swift-async-algorithms](https://github.com/apple/swift-async-algorithms) | 1.1.5 | [Apache-2.0 (contains runtime library exception text)](https://raw.githubusercontent.com/apple/swift-async-algorithms/3da39bbc4e687d4192af7c9cf4eab805745a0b9c/LICENSE.txt) | `3da39bbc4e687d4192af7c9cf4eab805745a0b9c` |
| [swift-atomics](https://github.com/apple/swift-atomics) | 1.3.1 | [Apache-2.0 (contains runtime library exception text)](https://raw.githubusercontent.com/apple/swift-atomics/0442cb5a3f98ab802acb777929fdb446bda11a34/LICENSE.txt) | `0442cb5a3f98ab802acb777929fdb446bda11a34` |
| [swift-certificates](https://github.com/apple/swift-certificates) | 1.21.0 | [Apache-2.0](https://raw.githubusercontent.com/apple/swift-certificates/ff86b924ead66f853b8baf91f3c41926a8f36177/LICENSE.txt) | `ff86b924ead66f853b8baf91f3c41926a8f36177` |
| [swift-collections](https://github.com/apple/swift-collections) | 1.7.0 | [Apache-2.0 (contains runtime library exception text)](https://raw.githubusercontent.com/apple/swift-collections/a66de878e87ef5a3d5d390e0f6d9002aa5541a43/LICENSE.txt) | `a66de878e87ef5a3d5d390e0f6d9002aa5541a43` |
| [swift-configuration](https://github.com/apple/swift-configuration) | 1.2.1 | [Apache-2.0](https://raw.githubusercontent.com/apple/swift-configuration/3533f65d3e36dcdffc91ce34ef4d3c9c1887fd4b/LICENSE.txt) | `3533f65d3e36dcdffc91ce34ef4d3c9c1887fd4b` |
| [swift-crypto](https://github.com/apple/swift-crypto) | 4.5.2 | [Apache-2.0](https://raw.githubusercontent.com/apple/swift-crypto/da9d28d69ebe3894b18376c8f2395c2f37b8448f/LICENSE.txt) | `da9d28d69ebe3894b18376c8f2395c2f37b8448f` |
| [swift-distributed-tracing](https://github.com/apple/swift-distributed-tracing) | 1.5.0 | [Apache-2.0](https://raw.githubusercontent.com/apple/swift-distributed-tracing/cc504a45f6ce73ce6067837d7ac19fa67b229a56/LICENSE.txt) | `cc504a45f6ce73ce6067837d7ac19fa67b229a56` |
| [swift-http-structured-headers](https://github.com/apple/swift-http-structured-headers) | 1.7.0 | [Apache-2.0](https://raw.githubusercontent.com/apple/swift-http-structured-headers/933538faa42c432d385f02e07df0ace7c5ecfc47/LICENSE.txt) | `933538faa42c432d385f02e07df0ace7c5ecfc47` |
| [swift-http-types](https://github.com/apple/swift-http-types) | 1.8.0 | [Apache-2.0](https://raw.githubusercontent.com/apple/swift-http-types/bff4b6903cdc99dda49649dd52f46c11cfd3ed50/LICENSE.txt) | `bff4b6903cdc99dda49649dd52f46c11cfd3ed50` |
| [swift-log](https://github.com/apple/swift-log) | 1.15.1 | [Apache-2.0](https://raw.githubusercontent.com/apple/swift-log/9c6fb14227f55d8f711ce3847dc2f419fb0ecacb/LICENSE.txt) | `9c6fb14227f55d8f711ce3847dc2f419fb0ecacb` |
| [swift-nio](https://github.com/apple/swift-nio) | 2.103.0 | [Apache-2.0](https://raw.githubusercontent.com/apple/swift-nio/21de5f08c1a166a6dd293d0e587ad977bf8dac5d/LICENSE.txt) | `21de5f08c1a166a6dd293d0e587ad977bf8dac5d` |
| [swift-nio-extras](https://github.com/apple/swift-nio-extras) | 1.35.1 | [Apache-2.0](https://raw.githubusercontent.com/apple/swift-nio-extras/41449336c8ecfadac6b4b5be75f9c3c306e61ced/LICENSE.txt) | `41449336c8ecfadac6b4b5be75f9c3c306e61ced` |
| [swift-nio-http2](https://github.com/apple/swift-nio-http2) | 1.46.0 | [Apache-2.0](https://raw.githubusercontent.com/apple/swift-nio-http2/0f3e54e29c944c2e835ad52159da7d9e1c94ac69/LICENSE.txt) | `0f3e54e29c944c2e835ad52159da7d9e1c94ac69` |
| [swift-nio-ssl](https://github.com/apple/swift-nio-ssl) | 2.37.5 | [Apache-2.0](https://raw.githubusercontent.com/apple/swift-nio-ssl/322f3c2a4a21df31c84ca416bf65ee5e9059e440/LICENSE.txt) | `322f3c2a4a21df31c84ca416bf65ee5e9059e440` |
| [swift-nio-transport-services](https://github.com/apple/swift-nio-transport-services) | 1.28.0 | [Apache-2.0](https://raw.githubusercontent.com/apple/swift-nio-transport-services/67787bb645a5e67d2edcdfbe48a216cc549222d5/LICENSE.txt) | `67787bb645a5e67d2edcdfbe48a216cc549222d5` |
| [swift-numerics](https://github.com/apple/swift-numerics) | 1.1.1 | [Apache-2.0 (contains runtime library exception text)](https://raw.githubusercontent.com/apple/swift-numerics/0c0290ff6b24942dadb83a929ffaaa1481df04a2/LICENSE.txt) | `0c0290ff6b24942dadb83a929ffaaa1481df04a2` |
| [swift-protobuf](https://github.com/apple/swift-protobuf) | 1.38.1 | [Apache-2.0 (contains runtime library exception text)](https://raw.githubusercontent.com/apple/swift-protobuf/55d7a1cc5666b85c13464aea1c4b4a90feccb4c8/LICENSE.txt) | `55d7a1cc5666b85c13464aea1c4b4a90feccb4c8` |
| [swift-service-context](https://github.com/apple/swift-service-context) | 1.3.0 | [Apache-2.0](https://raw.githubusercontent.com/apple/swift-service-context/d0997351b0c7779017f88e7a93bc30a1878d7f29/LICENSE.txt) | `d0997351b0c7779017f88e7a93bc30a1878d7f29` |
| [swift-service-lifecycle](https://github.com/swift-server/swift-service-lifecycle) | 2.12.0 | [Apache-2.0](https://raw.githubusercontent.com/swift-server/swift-service-lifecycle/7f9326b0326ff86e3646295ea6e891f68c471c5e/LICENSE.txt) | `7f9326b0326ff86e3646295ea6e891f68c471c5e` |
| [swift-system](https://github.com/apple/swift-system) | 1.8.1 | [Apache-2.0 (contains runtime library exception text)](https://raw.githubusercontent.com/apple/swift-system/869129b7bf4ecc57b97d0193ad29690ca2134750/LICENSE.txt) | `869129b7bf4ecc57b97d0193ad29690ca2134750` |
| [zstd](https://github.com/facebook/zstd) | 1.5.7 | [BSD-family (see pinned text)](https://raw.githubusercontent.com/facebook/zstd/f8745da6ff1ad1e7bab384bd1f9d742439278e99/LICENSE) | `f8745da6ff1ad1e7bab384bd1f9d742439278e99` |
