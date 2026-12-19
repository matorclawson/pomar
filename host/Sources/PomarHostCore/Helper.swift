import Containerization
import Foundation

/// The per-attempt VM-owning process. It boots one vsock-only guest, runs the
/// attempt's command, and stops and deletes the guest when the command ends or
/// when asked to stop. Its only outputs are files in the attempt's state
/// directory: status.json (phases) and output.log (guest stdout and stderr).
public enum Helper {
    /// The caps a helper gets when the manager passes none.
    public static let defaultCaps = (cpus: 2, memoryBytes: UInt64(1024 * 1024 * 1024))

    /// Parses the --cpus and --memory-bytes flags. An absent flag takes the
    /// default; a present one must be a positive integer, and memory at
    /// least 256 MiB. Returns nil on a bad value.
    public static func caps(cpus: String?, memoryBytes: String?) -> (cpus: Int, memoryBytes: UInt64)? {
        var c = defaultCaps
        if let s = cpus {
            guard let n = Int(s), n > 0 else { return nil }
            c.cpus = n
        }
        if let s = memoryBytes {
            guard let n = UInt64(s), n >= 256 * 1024 * 1024 else { return nil }
            c.memoryBytes = n
        }
        return c
    }

    /// Where a source lands in the guest, and the marker that releases the
    /// command once it has.
    public static let workDir = "/work"
    static let archiveInGuest = "/pomar/source"
    // In the job's home, which the job owns, so the job can remove it.
    static let readyMarker = "/pomar/job/.pomar-ready"

    /// A job with a source runs as this unprivileged uid and gid, with its
    /// own home directory.
    public static let jobUID: UInt32 = 1000
    public static let jobHome = "/pomar/job"

    /// Gives the job's uid a passwd and group entry when the image has none,
    /// so that user lookups in the job work.
    static let registerJobUser =
        "{ getent passwd \(jobUID) >/dev/null || echo 'pomar:x:\(jobUID):\(jobUID):pomar:\(jobHome):/bin/sh' >> /etc/passwd; } "
        + "&& { getent group \(jobUID) >/dev/null || echo 'pomar:x:\(jobUID):' >> /etc/group; }"

    /// The image's environment with HOME pointed at the job's home.
    public static func jobEnvironment(_ env: [String], home: String = jobHome) -> [String] {
        env.filter { !$0.hasPrefix("HOME=") } + ["HOME=\(home)"]
    }

    /// The job's HOME when it runs as the job user with no source.
    public static let jobHomeWithoutSource = "/tmp"

    /// Parses a yes-or-absent flag (--readonly-source, --job-user): nil is
    /// false, "yes" is true, and anything else is refused (nil).
    public static func yesFlag(_ v: String?) -> Bool? {
        switch v {
        case nil: return false
        case "yes": return true
        default: return nil
        }
    }

    /// The guest's main process when the attempt has a source: it waits for
    /// the source to be in place, then runs the command in the work directory
    /// as itself (exec), so its exit is the attempt's.
    public static func shim(_ command: [String]) -> [String] {
        let script =
            "while [ ! -e \(readyMarker) ]; do sleep 0.05; done; rm -f \(readyMarker); "
            + "cd \(workDir) || exit 125; exec \"$@\""
        return ["/bin/sh", "-c", script, "pomar-job"] + command
    }

    /// Where a job leaves its named outputs, and where the shim stages the
    /// ones that pass its checks for the helper to copy out.
    public static let outputsInGuest = "/pomar/outputs"
    public static let outputsStage = "/pomar/outputs/.pomar-stage"

    /// The guest's main process when the attempt names outputs: as shim, but
    /// the command runs as a child, not in its place. When it exits, the shim
    /// kills every other process of the job's uid, so nothing can change a
    /// file after it is checked, then stages each named output that is a
    /// regular file (not a symbolic link) within what is left of the cap, and
    /// exits with the command's status. Names are the manager's (letters,
    /// digits, dot, dash and underscore; never a path or a leading dot).
    public static func shim(_ command: [String], outputs: [String], maxBytes: Int64) -> [String] {
        if outputs.isEmpty { return shim(command) }
        let names = outputs.joined(separator: " ")
        let script =
            "while [ ! -e \(readyMarker) ]; do sleep 0.05; done; rm -f \(readyMarker); "
            + "cd \(workDir) || exit 125; \"$@\"; rc=$?; kill -9 -1 2>/dev/null; "
            + "S=\(outputsStage); rm -rf \"$S\" && mkdir -m 700 \"$S\" || exit $rc; left=\(maxBytes); "
            + "for n in \(names); do f=\(outputsInGuest)/$n; "
            + "if [ -L \"$f\" ] || [ ! -f \"$f\" ]; then echo \"pomar: output $n: missing or not a regular file\" >&2; continue; fi; "
            + "s=$(wc -c < \"$f\"); s=$((s + 0)); "
            + "if [ \"$s\" -gt \"$left\" ]; then echo \"pomar: output $n: $s bytes, over what is left of the cap\" >&2; continue; fi; "
            + "cp \"$f\" \"$S/$n\" && left=$((left - s)); done; exit $rc"
        return ["/bin/sh", "-c", script, "pomar-job"] + command
    }

    /// Parses --outputs, --outputs-dir and --outputs-max: all three or none.
    /// The names go into the shim's script, so each is checked here as the
    /// manager checks it: 1 to 128 of letters, digits, dot, dash and
    /// underscore, starting with a letter or digit, and none repeated.
    /// Returns nil on a bad set.
    public static func outputsFlags(_ names: String?, dir: String?, max: String?) -> (
        names: [String], dir: String?, max: Int64
    )? {
        guard let names else {
            return dir == nil && max == nil ? ([], nil, 0) : nil
        }
        guard let dir, let m = max.flatMap({ Int64($0) }), m > 0 else { return nil }
        let list = names.split(separator: ",", omittingEmptySubsequences: false).map(String.init)
        let alnum = { (c: Character) in c.isASCII && (c.isLetter || c.isNumber) }
        for n in list {
            guard let first = n.first, alnum(first), n.count <= 128,
                n.allSatisfy({ alnum($0) || $0 == "." || $0 == "-" || $0 == "_" })
            else { return nil }
        }
        guard Set(list).count == list.count, list.count <= 16 else { return nil }
        return (list, dir, m)
    }

    /// Copies the staged outputs out of the guest, each on its own, into dir.
    /// A name the shim did not stage fails to copy and is left out; the
    /// manager records it as missing. Returns how many were copied.
    static func copyOutputs(_ container: LinuxContainer, names: [String], to dir: String) async -> Int {
        try? FileManager.default.createDirectory(
            atPath: dir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        var copied = 0
        for n in names {
            let dst = URL(fileURLWithPath: dir).appendingPathComponent(n)
            do {
                try await container.copyOut(
                    from: URL(fileURLWithPath: outputsStage + "/" + n), to: dst, createParents: false)
                copied += 1
            } catch {
                try? FileManager.default.removeItem(at: dst)
            }
        }
        return copied
    }

    /// The guest-side step that unpacks the copied archive and releases the
    /// shim. With the module proxy, it first waits (up to 10 s) for the
    /// proxy shim to be listening, so the command never starts without it.
    public static func extractCommand(
        waitForProxy: Bool = false, bundleSHA: String? = nil, outputs: Bool = false, readonlySource: Bool = false,
        waitForNPM: Bool = false
    ) -> [String] {
        let wait =
            waitForProxy
            ? "n=0; until [ -e \(proxyReady) ]; do n=$((n+1)); [ $n -gt 200 ] && { echo 'pomar: proxy shim not ready' >&2; exit 97; }; sleep 0.05; done; "
            : ""
        let waitNPM =
            waitForNPM
            ? "n=0; until [ -e \(npmReady) ]; do n=$((n+1)); [ $n -gt 200 ] && { echo 'pomar: npm shim not ready' >&2; exit 97; }; sleep 0.05; done; "
            : ""
        // A bundle becomes a repository with no remote: its branches arrive
        // as origin/* tracking refs, and the pinned commit is checked out
        // detached. No credential helper is configured.
        let unpack =
            bundleSHA.map {
                "git init -q \(workDir) && git -C \(workDir) fetch -q \(archiveInGuest) 'refs/heads/*:refs/remotes/origin/*' "
                    + "&& git -C \(workDir) -c advice.detachedHead=false checkout -q --detach \($0) "
                    + "&& test \"$(git -C \(workDir) rev-parse HEAD)\" = \($0)"
            } ?? "mkdir -p \(workDir) && tar -xf \(archiveInGuest) -C \(workDir)"
        return [
            "/bin/sh", "-c",
            wait + waitNPM + unpack + " && rm -f \(archiveInGuest) && \(registerJobUser) && mkdir -p \(jobHome) "
                + (readonlySource
                    ? "&& chown -R 0:0 \(workDir) && chmod -R a-w \(workDir) && chown -R \(jobUID):\(jobUID) \(jobHome) "
                        // Git refuses a repository its user does not own; the
                        // ownership is Pomar's choice, so this one is marked safe.
                        + (bundleSHA != nil ? "&& git config --system --add safe.directory \(workDir) " : "")
                    : "&& chown -R \(jobUID):\(jobUID) \(workDir) \(jobHome) ")
                + "&& { [ ! -d \(inputsInGuest) ] || chown -R \(jobUID):\(jobUID) \(inputsInGuest); } "
                + (outputs ? "&& mkdir -p \(outputsInGuest) && chown \(jobUID):\(jobUID) \(outputsInGuest) " : "")
                + "&& touch \(readyMarker)",
        ]
    }

    /// Parses --source-kind and --source-sha: a tar needs no SHA; a bundle
    /// needs a full lower-case hex SHA. Returns nil on a bad pair.
    public static func sourceKind(_ kind: String?, sha: String?) -> (bundle: Bool, sha: String?)? {
        switch kind ?? "tar" {
        case "tar":
            return (false, nil)
        case "bundle":
            guard let s = sha, s.count == 40, s.allSatisfy({ ("0"..."9").contains($0) || ("a"..."f").contains($0) }) else {
                return nil
            }
            return (true, s)
        default:
            return nil
        }
    }

    /// The guest end of the module proxy: the host socket is relayed to
    /// proxySocket, and the shim serves it on proxyListen.
    public static let proxySocket = "/run/pomar/goproxy.sock"
    public static let proxyListen = "127.0.0.1:7070"
    public static let inputsInGuest = "/pomar/inputs"
    public static let pinsInGuest = "/pomar/pins.json"

    /// The guest's DNS: no nameserver, since the guest has no interface.
    public static let noResolver = DNS(nameservers: [])
    static let proxyReady = "/pomar/shim.ready"

    /// The environment a command gets with the module proxy: GOPROXY only.
    /// The checksum database stays at its default, reached through the
    /// proxy; nothing that weakens checking is set.
    public static let proxyEnvironment = ["GOPROXY=http://\(proxyListen)"]

    /// The guest end of an npm class's registry: a second shim serves the
    /// relayed npmSocket on npmListen, and npm is pointed at it. Nothing else
    /// about npm is set: the lock's integrity is what npm checks.
    public static let npmSocket = "/run/pomar/npmproxy.sock"
    public static let npmListen = "127.0.0.1:7071"
    static let npmReady = "/pomar/shim-npm.ready"
    public static let npmEnvironment = ["npm_config_registry=http://\(npmListen)/"]

    /// Appends to a file; used for the guest's stdout and stderr.
    final class FileWriter: Writer, @unchecked Sendable {
        private let handle: FileHandle
        private let lock = NSLock()
        init(path: String) throws {
            if !FileManager.default.fileExists(atPath: path) {
                FileManager.default.createFile(atPath: path, contents: nil, attributes: [.posixPermissions: 0o600])
            }
            guard let h = FileHandle(forWritingAtPath: path) else {
                throw CocoaError(.fileNoSuchFile)
            }
            h.seekToEndOfFile()
            handle = h
        }
        func write(_ data: Data) throws {
            lock.lock()
            defer { lock.unlock() }
            handle.write(data)
        }
        func close() throws {}
    }

    /// Writes status.json atomically (temp file and rename in the same directory).
    static func writeStatus(_ dir: String, _ fields: [String: String]) {
        var f = fields
        f["time"] = ISO8601DateFormatter().string(from: Date())
        f["pid"] = String(getpid())
        guard let data = try? JSONSerialization.data(withJSONObject: f, options: [.sortedKeys]) else { return }
        let tmp = URL(fileURLWithPath: dir).appendingPathComponent(".status.json.tmp")
        let dst = URL(fileURLWithPath: dir).appendingPathComponent("status.json")
        do {
            try data.write(to: tmp)
            _ = try FileManager.default.replaceItemAt(dst, withItemAt: tmp)
        } catch {
            try? data.write(to: dst)
        }
    }

    /// Set by the SIGTERM handler; read by the run loop.
    final class StopFlag: @unchecked Sendable {
        private let lock = NSLock()
        private var value = false
        func set() { lock.lock(); value = true; lock.unlock() }
        var isSet: Bool { lock.lock(); defer { lock.unlock() }; return value }
    }

}
