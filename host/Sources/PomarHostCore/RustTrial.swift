import CryptoKit
import Containerization
import Foundation
import Darwin

extension AgentEnvironment {
    public struct RustTrial: Decodable, Sendable {
        public let options: Options
        public let disposable: Bool
        public let guestd: String
        public let launcher: String
        public let launcherSHA256: String

        public let scratchRoot: String
        public let baseSHA256: String
        public let keepFailedScratch: Bool

        static func overlaps(_ x: String, _ y: String) -> Bool {
            let a = x.lowercased(), b = y.lowercased()
            return a == "/" || b == "/" || a == b || a.hasPrefix(b + "/") || b.hasPrefix(a + "/")
        }

        // POSIX spelling agrees with Rust even when Foundation shortens /private/tmp.
        static func physical(_ path: String, allowMissing: Bool = false) throws -> String {
            guard path.hasPrefix("/"), !path.utf8.contains(0) else { throw CocoaError(.fileReadNoPermission) }
            var cursor = path
            var suffix = [String]()
            while true {
                if let ptr = Darwin.realpath(cursor, nil) {
                    defer { Darwin.free(ptr) }
                    let prefix = String(cString: ptr)
                    return suffix.reversed().reduce(prefix) { ($0 as NSString).appendingPathComponent($1) }
                }
                guard allowMissing, errno == ENOENT, cursor != "/" else { throw CocoaError(.fileReadNoPermission) }
                var st = stat()
                let leaf = (cursor as NSString).lastPathComponent
                guard lstat(cursor, &st) != 0, errno == ENOENT, !leaf.isEmpty, leaf != ".", leaf != ".."
                else { throw CocoaError(.fileReadNoPermission) }
                suffix.append(leaf)
                cursor = (cursor as NSString).deletingLastPathComponent
            }
        }

        static func privateDirectory(_ path: String) throws {
            var st = stat()
            guard path.hasPrefix("/"), try physical(path).utf8.elementsEqual(path.utf8),
                  lstat(path, &st) == 0, st.st_uid == geteuid(), st.st_mode & 0o177777 == 0o040700
            else { throw CocoaError(.fileReadNoPermission) }
        }

        static func trustedScratchParent(_ path: String) throws {
            var st = stat()
            guard path.hasPrefix("/"), try physical(path).utf8.elementsEqual(path.utf8),
                  lstat(path, &st) == 0, st.st_uid == geteuid(),
                  [mode_t(0o040700), mode_t(0o040755)].contains(st.st_mode & 0o177777)
            else { throw CocoaError(.fileReadNoPermission) }
        }

        static func location(_ path: String, environment: [String: String]) throws {
            try privateDirectory(path)
            let home = FileManager.default.homeDirectoryForCurrentUser.path
            if overlaps(path, "/Users/Shared") {
                let scratch = "/Users/Shared/zeo/tmp"
                try trustedScratchParent(scratch)
                var base = stat()
                guard lstat("/Users/Shared/zeo", &base) == 0,
                      base.st_uid == 0 || base.st_uid == geteuid(),
                      base.st_mode & 0o022 == 0 else { throw CocoaError(.fileReadNoPermission) }
                guard path.hasPrefix(scratch + "/") else { throw CocoaError(.fileReadNoPermission) }
                var parent = (path as NSString).deletingLastPathComponent
                while parent != scratch {
                    try privateDirectory(parent)
                    parent = (parent as NSString).deletingLastPathComponent
                }
            }
            var roots = [String]()
            for h in [home, environment["HOME"] ?? home] {
                roots += Self.stateRoots(h)
            }
            for key in ["POMAR_HOME", "POMAR_ROOT", "POMAR_VENUE", "POMAR_SESSION_ROOT", "POMAR_AGENT_ROOT", "POMAR_STORE"] {
                if let p = environment[key], !p.isEmpty { roots.append(p) }
            }
            if let p = environment["ZEO_ROOT"], !p.isEmpty { roots.append(p + "/state/pomar") }
            for root in roots {
                guard root.hasPrefix("/"), !overlaps(path, root),
                      !overlaps(path, try physical(root, allowMissing: true))
                else { throw CocoaError(.fileReadNoPermission) }
            }
            var dir = path
            while dir != "/" {
                for marker in ["sessions.sock", "seats", "sessions", "environments", "workspace.ext4",
                               "manager.sock", "seat.lock", "sessions.lock", "agent.sock", "seat.json", "agent-host.sock", "live-seats"] {
                    var st = stat()
                    guard lstat(dir + "/" + marker, &st) != 0, errno == ENOENT else { throw CocoaError(.fileReadNoPermission) }
                }
                dir = (dir as NSString).deletingLastPathComponent
            }
        }

        public var rpc: Bool? = nil
        public var credentialID: String? = nil
        public var credentialDigest: String? = nil
        public var ci: CIJob? = nil
        var diskInode: UInt64? = nil
        var diskDirectory: String {
            disposable ? options.directory : (options.directory as NSString).deletingLastPathComponent
        }

        func checkRetained(_ environment: [String: String]) throws {
            let o = options
            let name = String(o.environment.dropFirst(5))
            var st = stat()
            guard !disposable, !keepFailedScratch, o.requireRetainedDisk == true,
                  o.environment.hasPrefix("seat-"), !name.isEmpty,
                  let venue = environment["POMAR_VENUE"], let inode = diskInode,
                  diskDirectory == venue + "/retained/" + name,
                  o.directory == diskDirectory + "/" + o.incarnation,
                  o.rootfs == diskDirectory + "/workspace.ext4",
                  lstat(o.rootfs, &st) == 0, st.st_mode & 0o177777 == 0o100600,
                  st.st_uid == geteuid(), st.st_ino == inode, st.st_nlink == 1, st.st_size > 0
            else { throw CocoaError(.fileReadNoPermission) }
            var protected = environment
            protected.removeValue(forKey: "POMAR_VENUE")
            try Self.location(venue, environment: protected)
            for p in [venue + "/retained", diskDirectory, o.directory] { try Self.privateDirectory(p) }
        }

        func checkScratch(_ environment: [String: String]) throws {
            let d = scratchRoot
            let seed = (options.base as NSString).deletingLastPathComponent
            guard (ci != nil || (d + (disposable ? "/egress.sock" : "/history.sock")).utf8.count < 104), d == options.directory, options.store == d + "/store", (!disposable || options.rootfs == d + "/work.img"),
                  options.base == seed + "/base.img", !Self.overlaps(d, seed),
                  ["TMPDIR", "TMP", "TEMP"].allSatisfy({ environment[$0] == d + "/tmp" })
            else { throw CocoaError(.fileReadNoPermission) }
            if let ci {
                guard disposable, !keepFailedScratch, ci.valid, options.agent == nil,
                      let venue = environment["POMAR_VENUE"], options.incarnation.hasPrefix("ci-"),
                      options.environment == options.incarnation, options.session == options.incarnation,
                      options.codexArchive == options.sourceBundle,
                      d == venue + "/attempts/" + options.incarnation + "/vm"
                else { throw CocoaError(.fileReadNoPermission) }
                var roots = environment
                roots.removeValue(forKey: "POMAR_VENUE")
                try Self.location(venue, environment: roots)
                for p in [venue + "/attempts", venue + "/attempts/" + options.incarnation, d] { try Self.privateDirectory(p) }
            } else if disposable { try Self.location(d, environment: environment) }
            else { try checkRetained(environment) }
            try Self.location(seed, environment: environment)
            for p in [options.store, d + "/tmp", d + "/goproxy-cache", seed + "/store"] { try Self.privateDirectory(p) }
            let marker = seed + "/.pomar-disposable-trial"
            var m = stat()
            guard lstat(marker, &m) == 0, m.st_mode & S_IFMT == S_IFREG, m.st_mode & 0o222 == 0,
                  m.st_uid == geteuid(), m.st_nlink == 1, m.st_size <= 66, baseSHA256.utf8.count == 64,
                  try String(contentsOfFile: marker, encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines) == baseSHA256,
                  Set(try FileManager.default.contentsOfDirectory(atPath: seed)) == ["base.img", "store", ".pomar-disposable-trial"]
            else { throw CocoaError(.fileReadNoPermission) }
            guard let walk = FileManager.default.enumerator(atPath: options.store) else { throw CocoaError(.fileReadNoPermission) }
            for case let item as String in walk {
                var st = stat()
                let name = (item as NSString).lastPathComponent.lowercased()
                guard lstat(options.store + "/" + item, &st) == 0, st.st_uid == geteuid(),
                      st.st_mode & 0o022 == 0, st.st_mode & S_IFMT == S_IFDIR || (st.st_mode & S_IFMT == S_IFREG && st.st_nlink == 1),
                      !["seats", "sessions", "environments", "workspace.ext4", "seat.json", "sessions.sock", "seat.lock", "sessions.lock", "live-seats"].contains(name),
                      !name.hasPrefix("vm-status-") else { throw CocoaError(.fileReadNoPermission) }
            }
        }

        var baseStamp: [String: UInt64]? = nil
        var verifyFullDigest: Bool? = nil
        var boot: [String: UInt64]? = nil

        static func stamp(_ st: stat) -> [String: UInt64] {
            [
                "dev": UInt64(UInt32(bitPattern: st.st_dev)), "ino": UInt64(st.st_ino),
                "size": UInt64(truncatingIfNeeded: st.st_size),
                "mtime": UInt64(truncatingIfNeeded: st.st_mtimespec.tv_sec),
                "mtimeNs": UInt64(st.st_mtimespec.tv_nsec),
                "ctime": UInt64(truncatingIfNeeded: st.st_ctimespec.tv_sec),
                "ctimeNs": UInt64(st.st_ctimespec.tv_nsec),
                "mode": UInt64(st.st_mode), "uid": UInt64(st.st_uid), "links": UInt64(st.st_nlink)
            ]
        }

        static func now() -> UInt64 { clock_gettime_nsec_np(CLOCK_MONOTONIC) }

        func saveBoot(_ times: [String: UInt64]) throws {
            let end = Self.now()
            guard let start = times["start"], start < end else { throw CocoaError(.fileReadCorruptFile) }
            var entry: [String: Any] = ["agent": options.agent ?? "", "incarnation": options.incarnation,
                                        "total_boot_to_ready": end - start]
            for key in ["mode", "cloned", "copied", "seed_check", "store_clone", "rootfs_clone",
                        "vz_create_start", "guest_setup", "guestd_ready"] {
                guard let value = times[key] else { throw CocoaError(.fileReadCorruptFile) }
                entry[key] = value
            }
            for key in ["archive_check", "manager_init", "image_lookup", "launch_custody"] {
                if let value = times[key] { entry[key] = value }
            }
            try JSONSerialization.data(withJSONObject: entry, options: [.sortedKeys])
                .write(to: URL(fileURLWithPath: options.directory + "/boot.json"), options: .withoutOverwriting)
        }

        // Rust retains the shared lock and passes the identity it verified.

        func cloneDisk() throws {
            let o = options
            let fd = open(o.base, O_RDONLY | O_NOFOLLOW | O_CLOEXEC | O_NONBLOCK | O_SHLOCK)
            guard fd >= 0 else { throw CocoaError(.fileReadNoPermission) }
            defer { close(fd) }
            var st = stat()
            guard fstat(fd, &st) == 0, st.st_mode & S_IFMT == S_IFREG, st.st_uid == geteuid(),
                  st.st_nlink == 1, st.st_size > 0, st.st_mode & 0o7777 == 0o400 else { throw CocoaError(.fileReadNoPermission) }
            let original = Self.stamp(st)
            guard baseStamp == nil || baseStamp == original else { throw CocoaError(.fileReadCorruptFile) }
            let dir = open(scratchRoot, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)
            guard dir >= 0 else { throw CocoaError(.fileReadNoPermission) }
            defer { close(dir) }
            guard fclonefileat(fd, dir, "work.img", 0) == 0 else { throw CocoaError(.fileWriteUnknown) }
            var complete = false
            defer { if !complete { _ = unlinkat(dir, "work.img", 0) } }
            let clone = openat(dir, "work.img", O_RDONLY | O_NOFOLLOW | O_CLOEXEC)
            guard clone >= 0 else { throw CocoaError(.fileReadNoPermission) }
            let file = FileHandle(fileDescriptor: clone, closeOnDealloc: true)
            var current = stat(), fork = stat()
            guard fstat(clone, &fork) == 0, fork.st_mode & S_IFMT == S_IFREG,
                  fork.st_dev == st.st_dev, fork.st_ino != st.st_ino, fork.st_nlink == 1,
                  fork.st_uid == geteuid(), fork.st_size == st.st_size
            else { throw CocoaError(.fileReadCorruptFile) }
            if baseStamp == nil || verifyFullDigest == true {
                var digest = SHA256()
                while let data = try file.read(upToCount: 1024 * 1024), !data.isEmpty { digest.update(data: data) }
                guard digest.finalize().map({ String(format: "%02x", $0) }).joined() == baseSHA256
                else { throw CocoaError(.fileReadCorruptFile) }
            }
            guard fstat(fd, &current) == 0, Self.stamp(current) == original,
                  lstat(o.base, &current) == 0, Self.stamp(current) == original,
                  lstat(o.rootfs, &current) == 0, Self.stamp(current) == Self.stamp(fork),
                  fchmod(file.fileDescriptor, 0o600) == 0
            else { throw CocoaError(.fileReadCorruptFile) }
            complete = true
        }

        static let guestSHA = "32ee78bb5de2517600001bb327760b8e0ca94d10389b83c1d3e4585407cb64b2"

        // Only the two already authorized owner proxy listeners may preexist.
        func checkedShares() throws -> [DirectoryMount] {
            let mounts = options.mounts ?? []
            if mounts.isEmpty { return [] }
            let env = ProcessInfo.processInfo.environment
            guard !disposable, ci == nil, options.requireRetainedDisk == true,
                  let home = env["HOME"], let venue = env["POMAR_VENUE"],
                  !venue.isEmpty else { throw CocoaError(.fileReadNoPermission) }
            let seed = (options.base as NSString).deletingLastPathComponent
            var protected = [venue, seed, options.directory, home + "/.local/state/pomar"]
            for key in ["POMAR_HOME", "POMAR_ROOT", "POMAR_SESSION_ROOT", "POMAR_AGENT_ROOT", "POMAR_STORE"] {
                if let path = env[key], !path.isEmpty {
                    protected.append(try Self.physical(path, allowMissing: true))
                }
            }
            protected += try Self.productionRoots(home: home, environment: env)
            try DirectoryMount.validate(mounts, home: home, protected: protected)
            return mounts
        }

        // Where Pomar keeps state, config and logs under one home: the legacy
        // places and the ac.zeo ones it is moving to.
        static func stateRoots(_ home: String) -> [String] {
            [".pomar", ".local/state/pomar", "Library/Application Support/Pomar",
             "Library/Application Support/ac.zeo.pomar", "Library/Logs/ac.zeo/pomar",
             ".config/ac.zeo/pomar"].map { home + "/" + $0 }
        }

        // The production Pomar state the owner policy already protects, in
        // its configured and canonical spellings, even when it is missing.
        static func productionRoots(home: String, environment: [String: String]) throws -> [String] {
            var roots = stateRoots(home)
            if let z = environment["ZEO_ROOT"], !z.isEmpty { roots.append(z + "/state/pomar") }
            var all = [String]()
            for root in roots {
                guard root.hasPrefix("/") else { throw CocoaError(.fileReadNoPermission) }
                all.append(root)
                all.append(try physical(root, allowMissing: true))
            }
            return all
        }

        func reserve() throws {
            _ = try checkedShares()
            guard (credentialID == nil) == (credentialDigest == nil),
                  (!disposable && ci == nil) || (credentialID == nil && rpc != true)
            else { throw CocoaError(.fileReadNoPermission) }
            let o = options
            let ids = [o.environment, o.session, o.incarnation]
            let expected: Set<String> = ci == nil ? ["go.sock","egress.sock","tmp","goproxy-cache","store"] : ["tmp","goproxy-cache","store"]
            try checkScratch(ProcessInfo.processInfo.environment)
            guard AgentEnvironment.validVM(o, trial: disposable, retained: !disposable), o.environment.hasPrefix(ci != nil ? "ci-" : (disposable ? "trial-" : "seat-")),
                  ids.allSatisfy({ $0.first?.isLetter == true || $0.first?.isNumber == true }),
                  (ci != nil || o.agent != nil), o.seat == nil, o.seatLaunch == nil, (o.requireRetainedDisk == true) == !disposable,
                  o.qualificationFixture == nil, o.mailSocket == nil, o.notificationChannel == nil,
                  (o.controllerCapabilities ?? []).isEmpty, o.goProxySocket == o.directory + "/go.sock",
                  try Self.physical(o.directory).utf8.elementsEqual(o.directory.utf8),
                  guestd.hasPrefix("/"), launcher.hasPrefix("/"),
                  launcherSHA256.utf8.count == 64,
                  launcherSHA256.utf8.allSatisfy({ (48...57).contains($0) || (97...102).contains($0) }),
                  Set(try FileManager.default.contentsOfDirectory(atPath: o.directory)) == expected
            else { throw CocoaError(.fileReadNoPermission) }
            for path in (ci == nil ? [o.directory, o.goProxySocket, o.egressSocket] : [o.directory]) {
                var st = stat()
                guard lstat(path, &st) == 0, st.st_uid == geteuid(),
                      (st.st_mode & 0o170000) == (path == o.directory ? 0o040000 : 0o140000),
                      (st.st_mode & 0o777) == (path == o.directory ? 0o700 : 0o600)
                else { throw CocoaError(.fileReadNoPermission) }
            }
            let fd = open(o.directory + "/rust-reserved", O_CREAT | O_EXCL | O_NOFOLLOW | O_WRONLY, 0o600)
            guard fd >= 0 else { throw CocoaError(.fileWriteFileExists) }
            close(fd)
        }

        func publish() throws {
            let o = options
            let id = ["environment": o.environment, "session": o.session,
                      "incarnation": o.incarnation, "agent": o.agent ?? ""]
            try JSONEncoder().encode(id).write(to: URL(fileURLWithPath: o.directory + "/rust-trial.json"),
                                              options: .withoutOverwriting)
        }

        @discardableResult
        // Apple's default exec capabilities exclude CAP_SYS_ADMIN, so the guest root
        // share-check cannot remount a writable share. Grant it to that one
        // short-lived command and to no other exec: the supervisor that launches
        // the agent and every later command keep the default set.
        static func commandCapabilities(for name: String) -> LinuxCapabilities? {
            guard name == "share-check" else { return nil }
            var caps = LinuxCapabilities.defaultOCICapabilities
            caps.bounding.append(.sysAdmin)
            caps.effective.append(.sysAdmin)
            caps.permitted.append(.sysAdmin)
            return caps
        }

        func command(_ vm: LinuxContainer, _ name: String, _ script: String, timeout: Int64 = 25) async throws -> Bool {
            let capture = TrialDiagnostic()
            var code = -1
            do {
                let job = try await vm.exec(name) { config in
                    config.arguments = ["/bin/sh", "-ec", script]
                    config.stderr = capture
                    if let caps = Self.commandCapabilities(for: name) { config.capabilities = caps }
                }
                do {
                    try await job.start()
                    let result = try await job.wait(timeoutInSeconds: timeout)
                    code = Int(result.exitCode)
                    try await job.delete()
                } catch {
                    try? await job.kill(.kill)
                    try? await job.delete()
                    throw error
                }
                // Only the periodic health script may signal completed teardown.
                if name.hasPrefix("trial-health-") && code == 42 { return true }
                guard code == 0 else { throw CocoaError(.fileReadCorruptFile) }
                return false
            } catch {
                Self.keep(capture.summary(name, exit: code), from: name, in: options.directory)
                throw error
            }
        }

        // The first diagnosis is the nearest to the cause: a later, vaguer failure never replaces it.
        // A seat's diff and its cleanup are allowed to fail and say nothing about the trial.
        static func keep(_ evidence: Data, from name: String, in directory: String) {
            let path = directory + "/diagnostic.json"
            guard !name.hasPrefix("clear-"), !patchName(name), !FileManager.default.fileExists(atPath: path) else { return }
            try? evidence.write(to: URL(fileURLWithPath: path), options: .atomic)
        }

        // How the supervisor ended, for a failing check. The launcher may still be reaping it, and a
        // failed check ends the trial, so this is the one chance to read the record: wait a bounded
        // time, and say so when there is none.
        static let printExit = "n=0; while ! test -s /run/pomar/exit && [ \"$n\" -lt 30 ]; do n=$((n+1)); sleep 0.1; done; "
            + "cat /run/pomar/exit >&2 2>/dev/null || echo pomar-exit=unavailable >&2"
        // As an EXIT trap: nothing to wait for when the check passed (0) or the trial completed (42).
        static let showExit = "s=$?; if [ \"$s\" != 0 ] && [ \"$s\" != 42 ]; then \(printExit); fi"

        // The outbound relay resolves its target through the guest rootfs.
        // Keep the listener outside the container-private readiness mount.
        static let agentSocket = "/run/pomar-agent.sock"
        static let requireVacantSocket = """
            echo pomar-step=socket-agent >&2
            test ! -e \(agentSocket)
            test ! -L \(agentSocket)
            """

        static let runtimeMount = Containerization.Mount.any(
            type: "tmpfs", source: "tmpfs", destination: "/run/pomar",
            options: ["mode=0700", "nosuid", "nodev", "noexec", "size=1m"]
        )

        // Check the effective mount and inode. Never repair an unsafe directory in place.
        static let verifyRuntimeMount = """
            echo pomar-step=mount >&2
            test -d /run/pomar
            test ! -L /run/pomar
            test "$(stat -c '%u:%g:%a' /run/pomar)" = 0:0:700
            found=0
            while read -r source dest kind flags rest; do
                if [ "$dest" = /run/pomar ]; then
                    test "$found" = 0
                    test "$kind" = tmpfs
                    for required in rw nosuid nodev noexec; do
                        case ",$flags," in *,"$required",*) ;; *) exit 1 ;; esac
                    done
                    case ",$flags," in *,size=1024k,*|*,size=1m,*) ;; *) exit 1 ;; esac
                    found=1
                fi
            done < /proc/mounts
            test "$found" = 1
            """

        // Use separate relay destinations so this mount cannot mask either listener.
        func start(_ vm: LinuxContainer) async throws -> LinuxProcess {
            let o = options
            try await vm.copyIn(from: URL(fileURLWithPath: guestd), to: URL(fileURLWithPath: "/pomar/guestd"), mode: 0o700)
            try await vm.copyIn(from: URL(fileURLWithPath: launcher), to: URL(fileURLWithPath: "/pomar/launch"), mode: 0o700)
            try await command(vm, "trial-prepare", """
                umask 077
                echo pomar-step=hash-guest >&2
                echo '\(Self.guestSHA)  /pomar/guestd' | sha256sum -c -
                echo pomar-step=hash-launch >&2
                echo '\(launcherSHA256)  /pomar/launch' | sha256sum -c -
                echo pomar-step=socket-go >&2
                test -S /run/pomar-goproxy.sock
                echo pomar-step=socket-egress >&2
                test -S /run/pomar-egress.sock
                \(Self.verifyRuntimeMount)
                \(Self.requireVacantSocket)
                echo pomar-step=link-go >&2
                ln -s /run/pomar-goproxy.sock /run/pomar/goproxy.sock
                echo pomar-step=link-egress >&2
                ln -s /run/pomar-egress.sock /run/pomar/egress.sock
                echo pomar-step=output-dir >&2
                mkdir -p /pomar/outputs
                echo pomar-step=stage-dir >&2
                mkdir -m 0700 /pomar/outputs/.pomar-stage
                """)
            if rpc == true { try await command(vm, "rpc-vacant", "test ! -e /run/pomar-rpc.sock && test ! -L /run/pomar-rpc.sock") }
            if let id = credentialID { try await stageCredential(vm, id) }
            let job = try await vm.exec("trial-supervisor") { config in
                config.arguments = ["/pomar/launch", o.agent ?? "", o.environment, o.session, o.incarnation, self.rpc == true ? "rpc" : "pty", self.credentialID == nil ? "none" : "auth"]
            }
            try await job.start()
            try await command(vm, "trial-ready", """
                trap '\(Self.showExit)' EXIT
                cd /run/pomar
                echo pomar-step=supervisor >&2
                n=0
                until test -s live; do n=$((n+1)); if [ "$n" -ge 200 ]; then exit 124; fi; sleep 0.1; done
                \(healthScript(Self.health))
                """)
            return job
        }

        static let health = """
            cd /run/pomar
            echo pomar-step=health-socket >&2
            test -S \(agentSocket) && test ! -L \(agentSocket) || exit 1
            test "$(stat -c '%u:%g:%a' \(agentSocket))" = 0:0:600 || exit 1
            echo pomar-step=health-proxy >&2
            test -f go.ready && test -f egress.ready || exit 1
            echo pomar-step=health-supervisor >&2
            pid=$(cat live) || exit 1
            test "$(readlink /proc/$pid/exe)" = /pomar/guestd || exit 1
            kill -0 "$pid"
            """

        // The supervisor can disappear between two checks. Allow the launcher
        // to finish validating both proxy fences, worker count and the artifact.
        static let pollHealth = """
            trap '\(showExit)' EXIT
            cd /run/pomar
            if test -f complete; then exit 42; fi
            if (
                \(health)
            ); then exit 0; fi
            n=0
            until test -f complete; do
                n=$((n+1))
                if [ "$n" -ge 30 ]; then exit 1; fi
                sleep 0.1
            done
            exit 42
            """

        static let requestStop = """
            cd /run/pomar
            echo pomar-step=stop >&2
            if ! test -f complete; then touch stop; fi
            """

        func finish(_ vm: LinuxContainer, _ job: LinuxProcess) async throws {
            try await command(vm, "trial-stop", Self.requestStop)
            let result = try await job.wait(timeoutInSeconds: 15)
            try await job.delete()
            guard result.exitCode == 0 else {
                _ = try? await command(vm, "trial-stop", "echo pomar-step=supervisor >&2; \(Self.printExit); exit 1")
                throw CocoaError(.fileReadCorruptFile)
            }
            _ = try await Helper.copyArtifactOutputs(vm, names: ["trial.json"], to: options.directory + "/metrics",
                maximum: 4096, perFile: 4096, seconds: 10)
        }
    }

    public static func runTrial(_ trial: RustTrial) async -> Int32 {
        guard Entitlement.hasVirtualization() else { return 2 }
        do { try trial.reserve() } catch { return 2 }
        return await runVM(trial.options, trial: trial)
    }
}
