import Containerization
import Foundation
import CryptoKit
import os

/// Development agent VM owner. Its writable filesystem lives outside the
/// container directory and is retained on stop. CI Helper remains unchanged.
public enum AgentEnvironment {
    public struct SeatLaunch: Codable, Sendable {
        public var sandbox: String
        public var approvals: String
        public var network_access: Bool
        public var model: String
        public var effort: String
        public var cwd: String
        public var valid: Bool {
            let first = model.first
            return ["read-only", "workspace-write", "danger-full-access"].contains(sandbox)
                && ["never", "on-request"].contains(approvals)
                && ["medium", "high"].contains(effort)
                && cwd == "/work" && first != nil && (first!.isLetter || first!.isNumber)
                && model.utf8.count <= 128
                && model.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber || ".-_".contains($0)) }
                && (sandbox != "danger-full-access" || network_access)
                && (sandbox != "read-only" || !network_access)
        }
    }
    public struct Options: Codable, Sendable {
        public var mounts: [DirectoryMount]? = nil
        /// Set only from the ledger by `seat refresh`: move the retained
        /// checkout from refreshFrom to sourceSHA if its diff is still refreshLanded.
        public var refreshFrom: String? = nil
        public var refreshLanded: String? = nil
        /// "full" makes a guest flush reach media (F_FULLFSYNC) on the rootfs disk; nil keeps fsync.
        public var diskSync: String? = nil
        public var requireRetainedDisk: Bool? = nil
        public var seatLaunch: SeatLaunch? = nil
        public var environment: String
        public var session: String
        public var incarnation: String
        public var directory: String
        public var store: String
        public var rootfs: String
        public var base: String
        public var kernel: String
        public var initRef: String
        public var initDigest: String
        public var imageRef: String
        public var imageDigest: String
        public var codexArchive: String
        public var codexArchiveSHA256: String
        public var sourceBundle: String
        public var sourceSHA: String
        public var controlSocket: String
        public var egressSocket: String
        public var goProxySocket: String
        public var mailSocket: String? = nil
        public var notificationChannel: String? = nil
        public var cpus: Int
        public var memoryBytes: UInt64
        public var controllerCapabilities: [String]? = nil
        /// The coding agent: nil or "codex" (the default), "claude" or "agy". The
        /// pinned, hash-checked archive above is that agent's package.
        public var agent: String? = nil
        /// The pinned agent version, required for "claude" and "agy".
        public var agentVersion: String? = nil
        /// An owner-supplied synthetic file for a qualification profile only
        /// (agentenv QualificationFixture), placed once before the agent starts.
        public var qualificationFixture: QualificationFixture? = nil
        public var seat: String? = nil
    }

    /// The owner's synthetic qualification file: its source inside the host
    /// root's fixtures directory, its exact digest and size, and the one
    /// compiled guest destination.
    public struct QualificationFixture: Codable, Sendable, Equatable {
        public var source: String
        public var sha256: String
        public var size: Int
        public var destination: String
    }

    /// The only guest path a fixture may take: a Claude Code qualification
    /// environment's credential file (agentenv ClaudeQualificationDestination).
    public static let claudeQualificationDestination = "/pomar/job/.claude/.credentials.json"

    /// A fixture belongs to a Claude Code environment, at the compiled
    /// destination, with a sha256 and an exact size of at most 64 KiB.
    public static func validFixture(_ o: Options) -> Bool {
        guard let f = o.qualificationFixture else { return true }
        let hex = f.sha256.count == 64 && f.sha256.allSatisfy { ("0"..."9").contains($0) || ("a"..."f").contains($0) }
        return o.agent == "claude" && f.destination == claudeQualificationDestination && hex
            && f.size > 0 && f.size <= 64 * 1024 && f.source.hasPrefix("/") && f.source.split(separator: "/").allSatisfy { $0 != ".." && $0 != "." }
    }

    public enum FixtureError: Error, Equatable { case custody(String), digest, replaced }

    /// Reads the fixture's bytes with the owner's custody checked on the opened
    /// file itself: the source and its parent are the owner's, private and not
    /// symlinks; the file is regular, 0600, one link, of the exact size; the
    /// bytes read have the exact digest; and afterwards the path still names
    /// the same file and directory. A replacement is refused, never followed.
    /// afterRead is a test seam between the read and the recheck.
    public static func readFixture(_ f: QualificationFixture, afterRead: () -> Void = {}) throws -> Data {
        let parent = (f.source as NSString).deletingLastPathComponent
        var dirBefore = stat()
        guard lstat(parent, &dirBefore) == 0, (dirBefore.st_mode & S_IFMT) == S_IFDIR, dirBefore.st_uid == getuid(),
              dirBefore.st_mode & 0o077 == 0 else { throw FixtureError.custody("the fixtures directory") }
        let fd = open(f.source, O_RDONLY | O_NOFOLLOW | O_CLOEXEC)
        guard fd >= 0 else { throw FixtureError.custody("the source cannot be opened without following a link") }
        defer { close(fd) }
        var opened = stat()
        guard fstat(fd, &opened) == 0, (opened.st_mode & S_IFMT) == S_IFREG, opened.st_uid == getuid(),
              opened.st_mode & 0o777 == 0o600, opened.st_nlink == 1, Int(opened.st_size) == f.size
        else { throw FixtureError.custody("the source must be the owner's one regular 0600 file of the exact size") }
        var data = Data(count: f.size)
        let n = data.withUnsafeMutableBytes { read(fd, $0.baseAddress, f.size) }
        guard n == f.size else { throw FixtureError.custody("the source's size changed") }
        let digest = SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
        guard digest == f.sha256 else { throw FixtureError.digest }
        afterRead()
        var fileAfter = stat(), dirAfter = stat()
        guard lstat(f.source, &fileAfter) == 0, fileAfter.st_dev == opened.st_dev, fileAfter.st_ino == opened.st_ino,
              lstat(parent, &dirAfter) == 0, dirAfter.st_dev == dirBefore.st_dev, dirAfter.st_ino == dirBefore.st_ino
        else { throw FixtureError.replaced }
        return data
    }

    /// A seat's name, as seatdecl declares it: a lower-case letter, then up to
    /// 62 lower-case letters, digits or hyphens.
    public static func validSeatName(_ s: String) -> Bool {
        guard let first = s.first, first.isASCII, first.isLowercase, s.count <= 63 else { return false }
        return s.allSatisfy { $0.isASCII && ($0.isLowercase || $0.isNumber || $0 == "-") }
    }

    /// The agent an environment runs; anything else is refused.
    public static func validAgent(_ o: Options) -> Bool {
        switch o.agent ?? "codex" {
        case "codex":
            guard o.seat != nil || o.agentVersion == nil else { return false }
            if let s = o.seat {
                return o.seatLaunch?.valid == true && o.agentVersion == "0.160.0" && validSeatName(s)
                    && (o.controllerCapabilities ?? []).isEmpty && o.qualificationFixture == nil
            }
            return o.seatLaunch == nil
        case "agy":
            guard o.seatLaunch == nil, o.seat == nil, o.qualificationFixture == nil,
                  (o.controllerCapabilities ?? []).isEmpty,
                  let v = o.agentVersion, v.utf8.count <= 32, v.contains(".") else { return false }
            return v.split(separator: ".", omittingEmptySubsequences: false).allSatisfy { part in
                !part.isEmpty && part.utf8.allSatisfy { (48...57).contains($0) }
            }
        case "claude":
            guard o.seatLaunch == nil else { return false }
            // A dotted numeric version only. Controller capabilities pass
            // through: the guest broker enables them only for an
            // owner-selected Claude Code executable pinned as qualified
            // (agentenv qualifiedController), and refuses to start otherwise.
            guard let v = o.agentVersion, !v.isEmpty, v.count <= 32,
                  v.allSatisfy({ $0.isASCII && ($0.isNumber || $0 == ".") }), !v.hasPrefix("."), !v.hasSuffix(".") else { return false }
            if let s = o.seat {
                // A seat runs no headless bridge: no controller capabilities.
                guard validSeatName(s), (o.controllerCapabilities ?? []).isEmpty, o.qualificationFixture == nil else { return false }
            }
            return true
        default:
            return false
        }
    }

    public static func valid(_ o: Options) -> Bool { validVM(o, trial: false) }

    static func validVM(_ o: Options, trial: Bool, retained: Bool = false) -> Bool {
        guard retained || (o.mounts ?? []).isEmpty else { return false }
        let hex = { (s: String?, n: Int) in s.map { $0.utf8.count == n && $0.allSatisfy { "0123456789abcdef".contains($0) } } ?? false }
        guard (o.refreshFrom == nil && o.refreshLanded == nil) || (retained && hex(o.refreshFrom, 40) && hex(o.refreshLanded, 64)) else { return false }
        guard o.diskSync == nil || (retained && o.diskSync == "full") else { return false }
        let diskDir = retained ? (o.directory as NSString).deletingLastPathComponent : o.directory
        if retained && (trial || o.requireRetainedDisk != true || o.directory != diskDir + "/" + o.incarnation) { return false }
        let id: (String) -> Bool = { s in
            !s.isEmpty && s.count <= 128 && s.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "-" || $0 == "_") }
        }
        let sha: (String, Int) -> Bool = { s, n in s.count == n && s.allSatisfy { ("0"..."9").contains($0) || ("a"..."f").contains($0) } }
        return id(o.environment) && id(o.session) && id(o.incarnation)
            && validControllerCapabilities(o.controllerCapabilities ?? []) && validAgent(o) && validFixture(o)
            && sha(o.sourceSHA, 40) && sha(o.codexArchiveSHA256, 64)
            && o.cpus > 0 && o.cpus <= 4 && o.memoryBytes >= 512 * 1024 * 1024 && o.memoryBytes <= 8 * 1024 * 1024 * 1024
            && o.rootfs == diskDir + (trial ? "/work.img" : "/workspace.ext4")
            && o.controlSocket == o.directory + "/agent.sock"
            && o.egressSocket == o.directory + "/egress.sock"
            && (o.mailSocket == nil || (o.mailSocket == o.directory + "/mail.sock" && !(o.seat ?? "").isEmpty))
    }

    public static func validControllerCapabilities(_ names: [String]) -> Bool {
        names.count <= 16 && Set(names).count == names.count && names.allSatisfy { name in
            !name.isEmpty && name.utf8.count <= 64 && name.first!.isASCII && ("a"..."z").contains(String(name.first!))
                && name.allSatisfy { $0.isASCII && (("a"..."z").contains(String($0)) || ("0"..."9").contains(String($0)) || $0 == "_") }
        }
    }

    static func status(_ o: Options, _ phase: String, stopped: Bool = false, error: String = "",
                       stopRequest: String? = nil) {
        var values: [String: String] = ["environment": o.environment, "session": o.session, "incarnation": o.incarnation,
            "phase": phase, "vm_stopped": stopped ? "true" : "false", "error": error, "pid": String(getpid())]
        values["stop_request"] = stopRequest
        guard let data = try? JSONSerialization.data(withJSONObject: values, options: [.sortedKeys]) else { return }
        // Never replace a predecessor's legacy uncertain receipt.
        // Its reader syncs it before believing a request it names.
        try? data.write(to: URL(fileURLWithPath: o.directory + "/vm-status-" + o.incarnation + ".json"), options: [.atomic])
    }

    /// What the stop file asks in whose name. A bare stop file names nobody.
    static func stopRequest(_ directory: String) -> String? {
        let fd = open(directory + "/stop", O_RDONLY | O_NOFOLLOW | O_NONBLOCK)
        guard fd >= 0 else { return nil }
        defer { close(fd) }
        var info = stat()
        guard fstat(fd, &info) == 0, info.st_mode & S_IFMT == S_IFREG, info.st_uid == getuid(),
              info.st_size > 0, info.st_size <= 1024 else { return nil }
        var bytes = [UInt8](repeating: 0, count: Int(info.st_size))
        guard read(fd, &bytes, bytes.count) == bytes.count else { return nil }
        return String(bytes: bytes, encoding: .utf8)
    }

    /// Source is installed once. Restarts retain Git changes, Codex home and
    /// the root-owned broker journal. Retained shares are separate from the broker.
    // Only install the selected payload. A tar member cannot pick the destination.
    static let installAgy = """
        mkdir -p /opt/pomar-agy/bin /pomar/job/.gemini/antigravity-cli
        chmod 700 /pomar/job/.gemini /pomar/job/.gemini/antigravity-cli
        archive=/pomar/codex-package.tar.gz
        members=$(tar -tzf "$archive")
        member=$(printf '%s\\n' "$members" | grep -E '^([.]/)?(bin/)?(agy|antigravity)$')
        case "$member" in agy|./agy|bin/agy|./bin/agy|antigravity|./antigravity|bin/antigravity|./bin/antigravity) ;; *) exit 1 ;; esac
        tar -xOzf "$archive" "$member" > /opt/pomar-agy/bin/agy
        test -s /opt/pomar-agy/bin/agy
        chmod 755 /opt/pomar-agy /opt/pomar-agy/bin /opt/pomar-agy/bin/agy
        chmod -R go-w /opt/pomar-agy
        test -x /opt/pomar-agy/bin/agy
        chown -R 1000:1000 /pomar/job
        """

    public static func setupCommand(sourceSHA: String, agent: String = "codex", fixtureSHA256: String? = nil) -> [String] {
        // Codex: /opt/pomar-codex and CODEX_HOME. Claude Code: /opt/pomar-claude
        // and CLAUDE_CONFIG_DIR, and a stale bridge socket from a previous
        // boot removed (the broker refuses to replace one).
        let claude = agent == "claude"
        let path = agent == "agy" ? "/opt/pomar-agy/bin:/opt/pomar-agy" : claude ? "/opt/pomar-claude/bin" : "/opt/pomar-codex/codex-path"
        // A qualification fixture is placed once, on the environment's first
        // setup: its copied bytes' digest is checked again in the guest, and
        // it never replaces an existing file at its destination.
        var fixture = ""
        if claude, let sha = fixtureSHA256 {
            let dest = claudeQualificationDestination
            fixture = "; if [ ! -e /var/lib/pomar-agent/fixture-placed ]; then "
                + "test ! -e " + dest + " || { echo 'qualification fixture refused: its destination exists'; exit 1; }; "
                + "echo '" + sha + "  /pomar/qualification-fixture' | sha256sum -c - >/dev/null || { echo 'qualification fixture refused: digest'; exit 1; }; "
                + "install -o 1000 -g 1000 -m 0600 /pomar/qualification-fixture " + dest + "; touch /var/lib/pomar-agent/fixture-placed; fi; "
                + "rm -f /pomar/qualification-fixture"
        }
        let install = agent == "agy" ? installAgy : claude
            ? "mkdir -p /opt/pomar-claude /pomar/job/.claude; chmod 700 /pomar/job/.claude; rm -f /run/pomar-claude/bridge.sock; "
                + "tar -xzf /pomar/codex-package.tar.gz -C /opt/pomar-claude; "
                + "chmod -R go-w /opt/pomar-claude; chown -R 1000:1000 /pomar/job" + fixture
            : "mkdir -p /opt/pomar-codex /pomar/job/.codex; chmod 700 /pomar/job/.codex; "
                + "tar -xzf /pomar/codex-package.tar.gz -C /opt/pomar-codex; "
                + "chmod -R go-w /opt/pomar-codex; chown -R 1000:1000 /pomar/job"
        let script =
            "set -eu; " + Helper.registerJobUser + "; "
            + "mkdir -p /pomar/job /var/lib/pomar-agent; "
            + "mkdir -p /etc/profile.d; printf '%s\\n' 'export PATH=" + path + ":/pomar/job/.local/bin:/usr/local/go/bin:/usr/local/bin:/usr/bin:/bin' > /etc/profile.d/pomar-agent.sh; chmod 644 /etc/profile.d/pomar-agent.sh; "
            + "chmod 700 /var/lib/pomar-agent; "
            + "if [ ! -e /var/lib/pomar-agent/workspace-created ]; then "
            // A bundle recorded under its own branch name (the common case:
            // internal/mirror.Bundle names refs/heads/<branch>, never a
            // literal HEAD) has no ref literally called "HEAD" -- fetching
            // "HEAD" by name then fails with "couldn't find remote ref HEAD".
            // The wildcard refspec already used by Helper.swift's own bundle
            // unpack takes whatever ref the bundle actually has, by any name,
            // and the checkout below pins the exact commit regardless.
            + "git init -q /work; git -C /work fetch -q --tags /pomar/source.bundle 'refs/heads/*:refs/remotes/origin/*'; "
            + "git -C /work -c advice.detachedHead=false checkout -q --detach " + sourceSHA + "; "
            + "test \"$(git -C /work rev-parse HEAD)\" = " + sourceSHA + "; "
            + "chown -R 1000:1000 /work /pomar/job; touch /var/lib/pomar-agent/workspace-created; fi; "
            + install
        return ["/bin/sh", "-c", script]
    }

    static func ensureRootfs(_ o: Options) throws {
        if !FileManager.default.fileExists(atPath: o.rootfs) {
            guard o.requireRetainedDisk != true else { throw CocoaError(.fileNoSuchFile) }
            _ = try Rootfs.clone(base: o.base, to: o.rootfs)
        }
    }

    // Rebuild only root-owned, per-boot inputs and the metrics stage. Never
    // reinstall into a previously initialized job home or reset its checkout.
    static let retainedPrepare = """
        set -eu
        test ! -L /pomar
        test ! -L /pomar/outputs
        rm -f /pomar/guestd /pomar/launch /pomar/source.bundle /pomar/codex-package.tar.gz
        rm -rf /pomar/outputs/.pomar-stage
        """
    // Both scripts run on a fresh boot, before any agent process, so what the
    // check sees is what the apply resets. The check changes nothing: HEAD is the
    // old or new source and the seat diff is the one already landed. The apply
    // records that approval before its first mutation, so a retry after a cut at
    // any step finishes it. Git runs as the job user: the repository and its
    // configuration are agent-controlled. Ignored files are not part of a seat
    // diff: only the files untracked under the old ignore rules are removed, and
    // the check refuses a source that would overwrite an ignored one. `root` and
    // `asJob` let tests run these on the host.
    static let asJobUser = "setpriv --reuid=1000 --regid=1000 --clear-groups env HOME=/pomar/job"

    static func refreshCheck(from: String, to: String, landed: String, launcherSHA256: String,
                             root: String = "", asJob: String = asJobUser) -> String {
        let state = root + "/var/lib/pomar-agent", stage = root + "/pomar/outputs/.pomar-stage"
        return """
            set -eu
            head=$(\(asJob) git -C \(root)/work -c core.fsmonitor=false rev-parse HEAD)
            if [ "$(cat \(state)/refreshed-source 2>/dev/null)" = \(to) ] && [ "$head" = \(to) ]; then exit 0; fi
            [ "$head" = \(from) ] || [ "$head" = \(to) ]
            if [ "$(cat \(state)/refresh-approved 2>/dev/null)" = "\(from) \(to) \(landed)" ]; then exit 0; fi
            echo '\(launcherSHA256)  \(root)/pomar/launch' | sha256sum -c - >/dev/null
            rm -rf \(stage)
            mkdir -p \(root)/pomar/outputs
            mkdir -m 0700 \(stage)
            \(root)/pomar/launch --diff patch-0000000000000000
            echo '\(landed)  \(stage)/patch-0000000000000000' | sha256sum -c - >/dev/null
            rm -rf \(stage)
            bundle=\(root)/var/tmp/pomar-refresh.bundle lists=$(mktemp -d)
            rm -f $bundle; install -m 0444 \(root)/pomar/source.bundle $bundle
            git="\(asJob) git -C \(root)/work -c core.hooksPath=/dev/null -c core.fsmonitor=false -c core.quotePath=false"
            # The new source is read in a scratch repository, not the retained one.
            look=$(\(asJob) mktemp -d)
            \(asJob) git init -q --bare $look
            \(asJob) git -C $look fetch -q $bundle 'refs/heads/*:refs/heads/*'
            \(asJob) git -C $look -c core.quotePath=false ls-tree -r --name-only \(to) > $lists/target
            $git ls-files -o -i --exclude-standard > $lists/ignored
            awk 'FNR == 1 { f++ }
                f == 1 { t[$0] = 1; n = split($0, a, "/"); p = ""; for (i = 1; i < n; i++) { p = p (i > 1 ? "/" : "") a[i]; d[p] = 1 } next }
                { s = $0; sub("/$", "", s); if ((s in t) || (s in d)) exit 1
                  n = split(s, a, "/"); p = ""; for (i = 1; i < n; i++) { p = p (i > 1 ? "/" : "") a[i]; if (p in t) exit 1 } }' $lists/target $lists/ignored
            \(asJob) rm -rf $look
            rm -rf $lists $bundle
            """
    }

    static func refreshApply(from: String, to: String, landed: String,
                             root: String = "", asJob: String = asJobUser) -> [String] {
        let state = root + "/var/lib/pomar-agent", bundle = root + "/var/tmp/pomar-refresh.bundle"
        let git = "\(asJob) git -C \(root)/work -c core.hooksPath=/dev/null -c core.fsmonitor=false"
        let list = state + "/refresh-untracked-\(to)-\(landed)"
        return [
            "set -eu",
            "if [ \"$(cat \(state)/refreshed-source 2>/dev/null)\" = \(to) ] && [ \"$(\(git) rev-parse HEAD)\" = \(to) ]; then rm -f \(state)/refresh-approved; exit 0; fi",
            "echo '\(from) \(to) \(landed)' > \(state)/refresh-approved; sync",
            // Taken once, under the old ignore rules, before anything changes.
            "if [ ! -f \(list) ]; then \(git) ls-files -o --exclude-standard -z > \(list).part; mv \(list).part \(list); sync; fi",
            // A boot lost inside a git command leaves its lock. No agent process
            // has started on this one, so these have no live owner. Only the
            // locks git takes here; other files in the agent's .git stay.
            "\(asJob) rm -f " + ["index", "HEAD", "ORIG_HEAD", "packed-refs", "shallow"]
                .map { "\(root)/work/.git/\($0).lock" }.joined(separator: " "),
            "\(asJob) find \(root)/work/.git/refs -type f -name '*.lock' -delete",
            "rm -f \(bundle); install -m 0444 \(root)/pomar/source.bundle \(bundle)",
            "\(git) fetch -q --tags \(bundle) 'refs/heads/*:refs/remotes/origin/*'",
            "\(git) reset -q --hard \(to)",
            "cd \(root)/work; \(asJob) xargs -0 sh -c 'for f; do git --literal-pathspecs -c core.fsmonitor=false ls-files --error-unmatch -- \"$f\" >/dev/null 2>&1 || rm -rf -- \"$f\"; done' sh < \(list)",
            "\(git) -c advice.detachedHead=false checkout -q --detach \(to)",
            "test \"$(\(git) rev-parse HEAD)\" = \(to)",
            "rm -f \(bundle)",
            "echo \(to) > \(state)/refreshed-source; sync",
            "rm -f \(state)/refresh-approved \(list)",
        ]
    }
    static func installOnce(_ install: String) -> String {
        "set -eu; if [ ! -f /var/lib/pomar-agent/seat-installed ]; then\n" + install
            + "\ntouch /var/lib/pomar-agent/seat-installed; fi; test -d /work; test -d /pomar/job"
    }

    static func runVM(_ o: Options, trial: RustTrial) async -> Int32 {
        guard validVM(o, trial: trial.disposable, retained: !trial.disposable), Entitlement.hasVirtualization() else { return 2 }
        // Unix/vsock relay peers disappear on ordinary controller disconnect.
        // Let writers report EPIPE; the default SIGPIPE action would kill this
        // VM owner and every guest task before a stop receipt could be filed.
        signal(SIGPIPE, SIG_IGN)
        let stop = Helper.StopFlag()
        signal(SIGTERM, SIG_IGN)
        let sigterm = DispatchSource.makeSignalSource(signal: SIGTERM, queue: .global())
        sigterm.setEventHandler { stop.set() }; sigterm.resume()
        status(o, "booting")
        var manager: ContainerManager
        var ownedContainer: LinuxContainer?
        var times = trial.boot ?? [:]
        var trialDisk = false
        var safeToRemove = true
        defer {
            if trialDisk, safeToRemove, !trial.keepFailedScratch { _ = unlink(o.rootfs) }
        }
        var stage = "verify-artifacts"
        do {
            // Spans between the older phases. They overlap none of them.
            var mark = RustTrial.now()
            func span(_ key: String) {
                let now = RustTrial.now()
                times[key] = now - mark
                mark = now
            }
            let archive = try Data(contentsOf: URL(fileURLWithPath: o.codexArchive))
            let digest = SHA256.hash(data: archive).map { String(format: "%02x", $0) }.joined()
            guard digest == o.codexArchiveSHA256 else { throw CocoaError(.fileReadCorruptFile) }
            span("archive_check")
            let tracer = OSSignposter(subsystem: "ac.zeo.pomar.pomar-host", category: "Boot")
            let signpostID = tracer.makeSignpostID()
            do {
                let outer = tracer.beginInterval("manager_init", id: signpostID)
                defer { tracer.endInterval("manager_init", outer) }
                let kernelInterval = tracer.beginInterval("kernel_prepare", id: signpostID)
                let kernel = HostInfo.kernel(atPath: o.kernel)
                tracer.endInterval("kernel_prepare", kernelInterval)
                let rootInterval = tracer.beginInterval("store_url", id: signpostID)
                let storeURL = URL(fileURLWithPath: o.store)
                tracer.endInterval("store_url", rootInterval)
                let initInterval = tracer.beginInterval("container_manager_init", id: signpostID)
                defer { tracer.endInterval("container_manager_init", initInterval) }
                manager = try await ContainerManager(kernel: kernel, initfsReference: o.initRef,
                    root: storeURL, network: nil)
            }
            span("manager_init")
            let initImage = try await manager.imageStore.get(reference: o.initRef)
            let image = try await manager.imageStore.get(reference: o.imageRef)
            guard initImage.digest == o.initDigest, image.digest == o.imageDigest else { throw CocoaError(.fileReadCorruptFile) }
            span("image_lookup")
            let diskStart = RustTrial.now()
            if trial.disposable { try trial.cloneDisk() }
            else { try trial.checkRetained(ProcessInfo.processInfo.environment) }
            times["rootfs_clone"] = RustTrial.now() - diskStart
            trialDisk = trial.disposable
            stage = "record-launch-custody"
            mark = RustTrial.now()
            try AgentLaunchCustody.write(directory: trial.diskDirectory, rootfs: o.rootfs,
                environment: o.environment, session: o.session, incarnation: o.incarnation, sourceSHA: o.sourceSHA, trialDisk: trial.disposable)
            // The external rootfs does not create the container's boot-log
            // directory, unlike the CI clone located within that directory.
            stage = "prepare-container"
            try FileManager.default.createDirectory(atPath: o.store + "/containers/agent-" + o.environment + "-" + o.incarnation,
                withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
            span("launch_custody")
            let vmStart = RustTrial.now()
            let container = try await manager.create("agent-" + o.environment + "-" + o.incarnation,
                image: image, rootfs: Rootfs.mount(o.rootfs, fullSync: o.diskSync == "full"), networking: false) { config in
                    config.cpus = o.cpus; config.memoryInBytes = o.memoryBytes
                    config.process.arguments = ["/bin/sh", "-c", "while :; do sleep 3600; done"]
                    config.process.stdout = try Helper.FileWriter(path: o.directory + "/vm.log")
                    config.process.stderr = config.process.stdout
                    config.interfaces = []; config.dns = Helper.noResolver
                    // Let the runtime mount the private relay directory before guest exec.
                    config.mounts.append(RustTrial.runtimeMount)
                    for share in try trial.checkedShares() {
                        config.mounts.append(Containerization.Mount.share(
                            source: share.source, destination: share.destination, options: share.flags))
                    }
                    if trial.credentialID != nil { config.mounts.append(RustTrial.credentialMount) }
                    config.sockets = trial.ci != nil ? [] : [
                        UnixSocketConfiguration(source: URL(fileURLWithPath: trial.rpc == true ? "/run/pomar-rpc.sock" : RustTrial.agentSocket),
                            destination: URL(fileURLWithPath: trial.rpc == true ? o.directory + "/rpc.sock" : o.controlSocket), permissions: .init(rawValue: 0o600), direction: .outOf),
                        UnixSocketConfiguration(source: URL(fileURLWithPath: o.egressSocket),
                            destination: URL(fileURLWithPath: "/run/pomar-egress.sock"), permissions: .init(rawValue: 0o600), direction: .into),
                        UnixSocketConfiguration(source: URL(fileURLWithPath: o.goProxySocket),
                            destination: URL(fileURLWithPath: "/run/pomar-goproxy.sock"), permissions: .init(rawValue: 0o600), direction: .into),
                    ]
                }
            ownedContainer = container
            stage = "create-vm"
            safeToRemove = false
            _ = try trial.checkedShares()
            try await container.create(); try await container.start()
            times["vz_create_start"] = RustTrial.now() - vmStart
        } catch {
            let failure = stage + " failed"
            if let container = ownedContainer {
                do {
                    try await container.stop()
                safeToRemove = true
                    status(o, "boot-failed-stopped", stopped: true, error: failure)
                } catch {
                    status(o, "boot-uncertain", error: failure + ", stop uncertain")
                }
            } else {
                // No create/start was attempted. This is a positive
                // non-execution receipt, not an inferred process absence.
                status(o, "boot-not-created", stopped: true, error: failure)
            }
            return 1
        }
        guard let container = ownedContainer else { return 1 }
        // Set only when a stop file is why a healthy guest is being stopped.
        var askedBy: String?
        do {
            if let ci = trial.ci {
                try await trial.executeCI(container, ci, stop)
            } else {
                let setupStart = RustTrial.now()
                if !trial.disposable {
                    let checks = (o.mounts ?? []).map { $0.guestCheck }
                    if !checks.isEmpty {
                        try await trial.command(container, "share-check", checks.joined(separator: "\n"))
                    }
                    try await trial.command(container, "retained-prepare", Self.retainedPrepare)
                }
                try await container.copyIn(from: URL(fileURLWithPath: o.codexArchive), to: URL(fileURLWithPath: "/pomar/codex-package.tar.gz"), mode: 0o600)
                try await container.copyIn(from: URL(fileURLWithPath: o.sourceBundle), to: URL(fileURLWithPath: "/pomar/source.bundle"), mode: 0o600)
                let install = setupCommand(sourceSHA: o.sourceSHA, agent: o.agent ?? "codex")[2]
                try await trial.command(container, "agent-setup", trial.disposable ? install : Self.installVendor(install, agent: o.agent ?? "codex", digest: o.codexArchiveSHA256), timeout: 180)
                if let from = o.refreshFrom, let landed = o.refreshLanded {
                    // The guest diff runs before any agent process exists.
                    try await container.copyIn(from: URL(fileURLWithPath: trial.launcher), to: URL(fileURLWithPath: "/pomar/launch"), mode: 0o700)
                    // Stage names tell the owner whether anything can have changed.
                    try await trial.command(container, "seat-refresh", Self.refreshCheck(from: from, to: o.sourceSHA, landed: landed, launcherSHA256: trial.launcherSHA256), timeout: 180)
                    try await trial.command(container, "seat-refresh-apply", Self.refreshApply(from: from, to: o.sourceSHA, landed: landed).joined(separator: "\n"), timeout: 180)
                }
                times["guest_setup"] = RustTrial.now() - setupStart
                let readyStart = RustTrial.now()
                let broker = try await trial.start(container)
                times["guestd_ready"] = RustTrial.now() - readyStart
                try trial.saveBoot(times)
                try trial.publish()
                status(o, "running")
                var ticks = 0
                var unhealthy = false
                while !stop.isSet && !FileManager.default.fileExists(atPath: o.directory + "/stop") {
                    try await Task.sleep(for: .milliseconds(250))
                    ticks += 1
                    if !trial.disposable { await trial.handleDiff(container) }
                    if ticks % 8 == 0 {
                        if try await trial.command(container, "trial-health-\(ticks)", trial.healthScript(RustTrial.pollHealth)) { unhealthy = true; break }
                    }
                }
                if !unhealthy && !stop.isSet { askedBy = Self.stopRequest(o.directory) }
                // Stop confirmation, not reporting revocation, is the execution fence.
                status(o, "stopping")
                try await trial.finish(container, broker)
            }
            try await container.stop()
            safeToRemove = true
            do {
                try manager.delete("agent-" + o.environment + "-" + o.incarnation)
                guard !trial.disposable || unlink(o.rootfs) == 0 else { throw CocoaError(.fileWriteUnknown) }
                trialDisk = false
            } catch {
                status(o, "cleanup-failed", stopped: true)
                return 1
            }
            status(o, "stopped", stopped: true, stopRequest: askedBy)
            return 0
        } catch {
            let failure = "trial failed"
            do {
                try await container.stop()
                safeToRemove = true
                status(o, "failed-stopped", stopped: true, error: failure)
            } catch {
                // Preserve the disk and uncertainty when stop itself fails.
                status(o, "stop-uncertain", error: failure + ", stop uncertain")
            }
            return 1
        }
    }
}
