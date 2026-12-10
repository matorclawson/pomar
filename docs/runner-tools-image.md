# Local ARM64 runner tools

`node24-python314-chromium` names the guest-qualified local OCI layout
`localhost/pomar/runner-tools:20261007-v5`. It is not published in a registry.
Its index is `sha256:498c46febe123361a398475cdf47da02426ee1b6d6982ca15f190ac5bcc320bd`;
its ARM64 manifest is
`sha256:ab317bddf37bbc3bc03e5f51b40636512b9e2ef1266983791e8e439e24a4d7ae`.
The owner obtains the exact prepared layout through the private adoption
packet. Adding this catalogue entry does not install a daemon or admit a class.

```sh
pomar image load -root DATA_ROOT -host-bin SIGNED_HELPER \
  -layout REVIEWED_LAYOUT -catalogue node24-python314-chromium
pomar base build -root DATA_ROOT -host-bin SIGNED_HELPER \
  -image node24-python314-chromium
```

The explicit catalogue load derives the reference and ARM64 pin from code,
checks the staged layout's index, manifest and reference against that entry,
then invokes the existing checked loader. It does not replace an existing
store reference. Ordinary image loads still refuse catalogue repositories.
The local tag is a store lookup, not an execution authority: both the base
builder and guest helper refuse an index digest different from the catalogue.
An unavailable layout is not silently replaced with a registry image.

The image combines pinned official Node24.21.0/npm11.19.0 with GCC12.2,
Make4.3 and matching local Node headers; official CPython3.14.0's `/usr/local`
payload; uv0.12.23; authenticated Debian Chromium154.0.8037.92/runtime/font
data; and the locked Pillow12.3.0 ARM64 wheel. Public component identities
are in [runner-tools-image.json](runner-tools-image.json). No package or
maintainer script ran on the host. Package paths under `/bin`, `/sbin`,
`/lib` and `/lib64` are normalised to the merged `/usr` hierarchy. The
official Node layer's empty bundled npm `.npmrc` is omitted; the credential
checker remains unchanged.

The Python environment at `/work/.venv` contains only the pinned interpreter
links and Pillow. The immutable `uv` wrapper executes the pinned native
binary with frozen/offline operation, no interpreter downloads and that
fixed environment. This remains effective when a reviewed source's child
environment omits UV policy variables. Additional Python dependencies need
a newly reviewed image; there is no general runtime PyPI route.

On 2026-10-07 the exact image passed Pomar's OCI checker and a source-bearing
Linux guest check at UID/GID1000, 2 CPU/4 GiB and loopback-only networking.
The guest compiled and loaded a local-header N-API addon, retained the locked
Python environment through the source's `clean-all`, performed frozen/offline
checks with policy variables absent, rendered a pinned source font through
the source's actual Chromium module, captured PNG and converted it to WebP
with the existing Pillow program. Source stayed clean; the helper exited
and the VM/container were deleted. Original failures and success receipts
remain in the private recovery records.

These checks qualify the combined tools. They do not qualify a project's
complete CI gate, the named-source database addon fixture, permanent class
adoption, production rendering, runtime admission or deployment. A real
release still requires an independently pinned base/kernel/helper and
signer, reviewed source/input identity, measured shared capacity and the
project's complete fixed gate.


## Rebuilt layout: `node24-python314-chromium-v6`

The `20261007-v5` layout is no longer held anywhere, and a rebuild cannot
reproduce its digest. `node24-python314-chromium-v6` names the layout
`localhost/pomar/runner-tools:20261210-v6`, rebuilt on 2026-12-10 from the
recorded inputs in [runner-tools-image.json](runner-tools-image.json), with no
Docker and nothing from the image run on the host. Its index is
`sha256:3688486df8e611d3277307a7d0f21096f2fd61685b86dec49a5c53a79648ebb1`;
its ARM64 manifest is
`sha256:cce0a0b0ba26b0901b29e2c830b11aa60c72aae811b5f165f77dceb158920ad6`.

- Every recorded input matched its recorded sha256 and size: both base
  images by digest, the 111 Debian packages, the uv binary and the Pillow
  wheel. Three of the packages, `chromium` and `chromium-common`
  154.0.8037.92-1~deb12u1 and `libcups2` 2.4.2-3+deb12u9, have left the
  Debian mirrors and came from snapshot.debian.org.
- The native uv is the `uv-aarch64-unknown-linux-musl` release binary of
  0.12.23, the binary the recorded `native_sha256` names.
- The rewritten npm layer, minus the empty `.npmrc`, has exactly the
  recorded `new_diff_id`.
- Git 2.39.5 (`1:2.39.5-0+deb12u3`) comes from the pinned Node base itself,
  as it did in v5; no package was added for it.
- Five of the six files in
  [runner-tools-image.files.sha256](runner-tools-image.files.sha256) match.
  The `uv` wrapper's bytes were not recorded, so it was written again with
  the documented behaviour (frozen, offline, no interpreter downloads, the
  fixed `/work/.venv`). Its hash is new, and
  [runner-tools-image-v6.files.sha256](runner-tools-image-v6.files.sha256)
  lists it. `/work/.venv` is assembled again too, so its export is not the
  recorded one.

```sh
pomar image check -layout REVIEWED_LAYOUT \
  -digest sha256:cce0a0b0ba26b0901b29e2c830b11aa60c72aae811b5f165f77dceb158920ad6 \
  -files docs/runner-tools-image-v6.files.sha256 -files-root /
pomar image load -root DATA_ROOT -host-bin SIGNED_HELPER \
  -layout REVIEWED_LAYOUT -catalogue node24-python314-chromium-v6
```

Pomar's checker passed this layout with the v6 files manifest on
2026-12-10. That qualifies none of what the v5 guest checks covered; a
guest run of this layout is its own record.

## Synthetic staging ownership regression

`TestStageFilesOwnsEveryReachedSourceBlob` builds a temporary linux/arm64 OCI
layout with two distinct, uncompressed synthetic payload layers. It checks the
expected file-byte hashes, stages the layout, and snapshots every staged file.
It then changes the source manifest and each reached payload layer in place.
After each change, every staged byte must remain unchanged and the staged layout
must still pass `CheckFiles`. In-place writes expose payload hard links that a
rename would leave untouched.

This is a static regression of the existing `StageFiles`/`CheckFiles` behavior.
It downloads and executes no image or tool and does not qualify a runtime,
image, permanent class, or deployment.
