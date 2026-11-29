# Third-party licenses

Swift Package Manager fetches the dependencies pinned in the source
repository's `host/Package.resolved`. Each dependency keeps its
own license and notices. [`SWIFTPM-LICENSES.tsv`](SWIFTPM-LICENSES.tsv) lists
the upstream license file and its SHA-256 for each pinned revision. Some
projects include additional terms or notices alongside the listed file.
When redistributing dependencies, retain their applicable licenses and
notices. Pomar binary archives include those texts from the pinned SwiftPM
checkouts in `THIRD-PARTY-LICENSES.txt`.

The initial Swift rules in `.gitignore` come from GitHub's
[`Swift.gitignore` template](https://github.com/github/gitignore/blob/eeb775f7cbd229e8cd487ef06a1176dc239201d9/Swift.gitignore)
under [CC0-1.0](https://github.com/github/gitignore/blob/eeb775f7cbd229e8cd487ef06a1176dc239201d9/LICENSE).

## Go system interfaces

Linux binaries may include portions of `golang.org/x/sys`. The pinned version
and checksums are recorded in `DEPS.md`. Its license follows.

```text
Copyright 2009 The Go Authors.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

   * Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.
   * Redistributions in binary form must reproduce the above
copyright notice, this list of conditions and the following disclaimer
in the documentation and/or other materials provided with the
distribution.
   * Neither the name of Google LLC nor the names of its
contributors may be used to endorse or promote products derived from
this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

```
