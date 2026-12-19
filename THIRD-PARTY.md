# Third-party attribution

[DEPS.md](DEPS.md) lists every locked package. Pomar's MIT grant covers its own contributions. Each upstream project retains its copyright and terms.

- [CARGO-LICENSES.tsv](CARGO-LICENSES.tsv) records the Cargo registry archive SHA-256 and a license reference for each exact release. Follow the source links in DEPS.md to the published manifest and license files. Review ring's composite LICENSE and bundled sources, the Unicode data terms in unicode-ident and the trust data in webpki-roots separately.
- [SWIFTPM-LICENSES.tsv](SWIFTPM-LICENSES.tsv) gives each Swift revision, root license URL and the SHA-256 of that file. Entries retain the project's previous root-text classifications at unchanged revisions. Read additional notices in the checkout, including bundled libraries in swift-nio-ssl and zstd.
- The supplied Linux guest is pinned separately in tools/build-release.sh. Kernel, VM images, vendor tools and user-supplied workloads have separate provenance. Review them for each distribution.

## Reproduction

Run `make check` for the offline identity check. To update a lock, review the changed sources and notices, update the corresponding TSV, then run `python3 -B tools/attribution.py --write` and inspect the diff. Never carry a license digest across a changed source without checking it.

On a fully populated builder run `make upstream`. This reads Cargo's offline metadata and checks Swift checkout license bytes. Missing target-specific crates may require prefetching the full locked graph on an approved connected builder. The check compares simple Rust license alternatives independent of order. Inspect compound expressions and ring’s composite license manually. Before external binary publication collect all applicable license texts, notices and source obligations from the exact build inputs. The offline inventory checks identities and coverage only. It cannot establish redistribution clearance.
