import Darwin
import Foundation
import Testing
@testable import PomarHostCore

@Test func rustTrialRefusesNonDisposableOrRetainedProfiles() throws {
    var o = agentOptions()
    o.environment = "trial-demo"
    o.agent = "codex"
    func config(_ o: AgentEnvironment.Options, disposable: Bool) -> AgentEnvironment.RustTrial {
        .init(options: o, disposable: disposable, guestd: "/unused", launcher: "/unused",
              launcherSHA256: String(repeating: "a", count: 64), scratchRoot: o.directory, baseSHA256: "", keepFailedScratch: false)
    }
    #expect(throws: (any Error).self) { try config(o, disposable: false).reserve() }
    o.requireRetainedDisk = true
    #expect(throws: (any Error).self) { try config(o, disposable: true).reserve() }
    o.mounts = [DirectoryMount(source: "/unused", destination: "/mnt/data", readOnly: true,
                               allowGitWrite: false, device: 0, inode: 0)]
    #expect(throws: (any Error).self) { try config(o, disposable: true).checkedShares() }
    #expect(!AgentEnvironment.validVM(o, trial: true))
    #expect(AgentEnvironment.RustTrial.health.contains("go.ready"))
    #expect(AgentEnvironment.RustTrial.health.contains("egress.ready"))
    #expect(!AgentEnvironment.RustTrial.health.contains("/pomar/go.ready"))
}

@Test func trialScratchAndBaseCustody() throws {
    typealias Trial = AgentEnvironment.RustTrial
    let fm = FileManager.default
    // Resolve before budgeting. Darwin Foundation can ignore TMPDIR.
    // Stay inside the approved parent even when its spelling is long.
    let requested = ProcessInfo.processInfo.environment["POMAR_TEST_TMP_ROOT"] ?? fm.temporaryDirectory.path
    let base = try Trial.physical(requested)
    let template = base + "/p.XXXXXX"
    try #require((template + "/scratch/egress.sock").utf8.count < 104)
    var buffer = Array(template.utf8CString)
    let created = buffer.withUnsafeMutableBufferPointer { ptr in
        Darwin.mkdtemp(ptr.baseAddress!) != nil
    }
    try #require(created)
    let root = String(decoding: buffer.dropLast().map { UInt8(bitPattern: $0) }, as: UTF8.self)
    let d = root + "/scratch", seed = root + "/seed", parent = root + "/parent"
    defer { try? fm.removeItem(atPath: root) }
    for p in [d, seed, parent, d + "/tmp", d + "/store", d + "/goproxy-cache", seed + "/store"] {
        try fm.createDirectory(atPath: p, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
    }
    for p in [root, d, d + "/prod"] {
        #expect(throws: (any Error).self) { try Trial.location(d, environment: ["POMAR_ROOT": p]) }
    }
    try fm.setAttributes([.posixPermissions: 0o755], ofItemAtPath: d)
    #expect(throws: (any Error).self) { try Trial.location(d, environment: [:]) }
    try fm.setAttributes([.posixPermissions: 0o700], ofItemAtPath: d)
    try Data().write(to: URL(fileURLWithPath: root + "/sessions.sock"))
    #expect(throws: (any Error).self) { try Trial.location(d, environment: [:]) }
    try fm.removeItem(atPath: root + "/sessions.sock")
    var o = agentOptions()
    o.directory = d
    o.rootfs = d + "/work.img"
    o.store = d + "/store"
    o.base = seed + "/base.img"
    let sha = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    let pin = seed + "/.pomar-disposable-trial"
    try Data(sha.utf8).write(to: URL(fileURLWithPath: pin))
    try fm.setAttributes([.posixPermissions: 0o400], ofItemAtPath: pin)
    try Data("abc".utf8).write(to: URL(fileURLWithPath: o.base))
    let trial = Trial(options: o, disposable: true, guestd: "/unused", launcher: "/unused",
                      launcherSHA256: sha, scratchRoot: d, baseSHA256: sha, keepFailedScratch: false)
    let env = ["TMPDIR": d + "/tmp", "TMP": d + "/tmp", "TEMP": d + "/tmp"]
    #expect(throws: (any Error).self) { try trial.checkScratch(["TMPDIR": parent]) }
    let socket = try Trial.physical(d) + "/egress.sock"
    try #require(socket.utf8.count < 104)
    try trial.checkScratch(env)
    #expect(throws: (any Error).self) { try trial.cloneDisk() }
    try fm.setAttributes([.posixPermissions: 0o400], ofItemAtPath: o.base)
    var st = stat()
    try #require(lstat(o.base, &st) == 0)
    var pinned = trial
    pinned.baseStamp = Trial.stamp(st)
    pinned.baseStamp?["mtimeNs"] = 1_000_000_000
    #expect(throws: (any Error).self) { try pinned.cloneDisk() }
    #expect(!fm.fileExists(atPath: o.rootfs))
    try trial.cloneDisk()
    try fm.removeItem(atPath: o.rootfs)
    pinned.baseStamp = Trial.stamp(st)
    var wrong = Trial(options: o, disposable: true, guestd: "/unused", launcher: "/unused",
                      launcherSHA256: sha, scratchRoot: d, baseSHA256: String(repeating: "0", count: 64),
                      keepFailedScratch: false)
    wrong.baseStamp = pinned.baseStamp
    wrong.verifyFullDigest = true
    #expect(throws: (any Error).self) { try wrong.cloneDisk() }
    #expect(!fm.fileExists(atPath: o.rootfs))
    try pinned.cloneDisk()
    try Data("mutated".utf8).write(to: URL(fileURLWithPath: o.rootfs))
    #expect(try Data(contentsOf: URL(fileURLWithPath: o.base)) == Data("abc".utf8))
    #expect(try fm.contentsOfDirectory(atPath: parent).isEmpty)
}

@Test func trialDiagnosticOnlyPublishesKnownFields() throws {
    let capture = TrialDiagnostic()
    try capture.write(Data("pomar-step=socket-go\npomar-step=mo".utf8))
    try capture.write(Data("unt\nmount: permission denied\nSECRET_SENTINEL\n".utf8))
    let data = capture.summary("trial-prepare", exit: 32)
    let obj = try #require(JSONSerialization.jsonObject(with: data) as? [String: Any])
    #expect(obj["reason"] as? String == "mount")
    #expect(obj["detail"] as? String == "permission")
    #expect(obj["exit"] as? Int == 32)
    #expect(!String(decoding: data, as: UTF8.self).contains("SECRET_SENTINEL"))
    let ready = TrialDiagnostic()
    try ready.write(Data("pomar-step=supervisor\n".utf8))
    #expect(String(decoding: ready.summary("trial-ready", exit: 124), as: UTF8.self).contains("timeout"))
}

@Test func trialHealthDistinguishesCompletionFromDeadSupervisor() throws {
    typealias Trial = AgentEnvironment.RustTrial
    let fm = FileManager.default
    let dir = fm.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try fm.createDirectory(at: dir, withIntermediateDirectories: false)
    defer { try? fm.removeItem(at: dir) }
    func shell(_ script: String) throws -> Int32 {
        let proc = Process()
        proc.currentDirectoryURL = dir
        proc.executableURL = URL(fileURLWithPath: "/bin/sh")
        proc.arguments = ["-ec", script.replacingOccurrences(of: "cd /run/pomar", with: "cd .")]
        proc.standardError = FileHandle.nullDevice
        try proc.run()
        proc.waitUntilExit()
        return proc.terminationStatus
    }
    let stop = dir.appendingPathComponent("stop")
    #expect(try shell(Trial.pollHealth) == 1)
    #expect(try shell(Trial.requestStop) == 0)
    try fm.removeItem(at: stop)
    try Data().write(to: dir.appendingPathComponent("complete"))
    #expect(try shell(Trial.pollHealth) == 42)
    #expect(try shell(Trial.health) == 1)
    #expect(try shell(Trial.requestStop) == 0)
    #expect(!fm.fileExists(atPath: stop.path))
}

@Test func trialRuntimeMountIsPrivateAndSetupLeavesItAlone() {
    let mount = AgentEnvironment.RustTrial.runtimeMount
    #expect(mount.type == "tmpfs")
    #expect(mount.source == "tmpfs")
    #expect(mount.destination == "/run/pomar")
    #expect(mount.options == ["mode=0700", "nosuid", "nodev", "noexec", "size=1m"])
    for agent in ["claude", "codex", "agy"] {
        let setup = AgentEnvironment.setupCommand(sourceSHA: String(repeating: "b", count: 40), agent: agent)[2]
        #expect(!setup.contains("/run/pomar;"))
        #expect(!setup.contains("/run/pomar/"))
    }
}

@Test func trialMountGuardRejectsUnsafeOrAmbiguousMounts() throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: false)
    defer { try? FileManager.default.removeItem(at: dir) }
    // Supply the Linux stat result and mount table to the real guard on Darwin.
    let script = AgentEnvironment.RustTrial.verifyRuntimeMount
        .replacingOccurrences(of: "/run/pomar", with: "./runtime")
        .replacingOccurrences(of: "/proc/mounts", with: "./mounts")
    try FileManager.default.createDirectory(at: dir.appendingPathComponent("runtime"), withIntermediateDirectories: false)
    func check(_ rows: String, inode: String = "0:0:700") throws -> Int32 {
        try Data(rows.utf8).write(to: dir.appendingPathComponent("mounts"))
        let job = Process()
        job.currentDirectoryURL = dir
        job.executableURL = URL(fileURLWithPath: "/bin/sh")
        job.arguments = ["-ec", "stat() { echo \"$INODE\"; }\n" + script]
        job.environment = ["INODE": inode]
        job.standardError = FileHandle.nullDevice
        try job.run()
        job.waitUntilExit()
        return job.terminationStatus
    }
    let row = "tmpfs ./runtime tmpfs rw,nosuid,nodev,noexec,relatime,size=1024k,mode=700 0 0\n"
    #expect(try check(row) == 0)
    for invalidRow in ["", row + row, row.replacingOccurrences(of: "tmpfs", with: "ext4"),
                   row.replacingOccurrences(of: "noexec,", with: ""),
                   row.replacingOccurrences(of: "1024k", with: "2048k"),
                   row.replacingOccurrences(of: "./runtime", with: "./runtime-other")] {
        #expect(try check(invalidRow) != 0)
    }
    for inode in ["0:0:755", "0:1000:700", "1000:0:700"] {
        #expect(try check(row, inode: inode) != 0)
    }
}

@Test func trialRelayUsesRootfsAndRefusesOccupiedPaths() throws {
    typealias Trial = AgentEnvironment.RustTrial
    #expect(Trial.agentSocket == "/run/pomar-agent.sock")
    #expect(!Trial.agentSocket.hasPrefix(Trial.runtimeMount.destination + "/"))
    #expect(Trial.health.contains("test -S /run/pomar-agent.sock"))
    #expect(Trial.health.contains("0:0:600"))
    let fm = FileManager.default
    let dir = fm.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try fm.createDirectory(at: dir, withIntermediateDirectories: false)
    defer { try? fm.removeItem(at: dir) }
    let endpoint = dir.appendingPathComponent("endpoint")
    func check() throws -> Int32 {
        let job = Process()
        job.currentDirectoryURL = dir
        job.executableURL = URL(fileURLWithPath: "/bin/sh")
        job.arguments = ["-ec", Trial.requireVacantSocket.replacingOccurrences(of: Trial.agentSocket, with: "./endpoint")]
        job.standardError = FileHandle.nullDevice
        try job.run()
        job.waitUntilExit()
        return job.terminationStatus
    }
    #expect(try check() == 0)
    let sentinel = Data("keep".utf8)
    try sentinel.write(to: endpoint)
    #expect(try check() != 0)
    #expect(try Data(contentsOf: endpoint) == sentinel)
    try fm.removeItem(at: endpoint)
    try fm.createSymbolicLink(atPath: endpoint.path, withDestinationPath: "absent")
    #expect(try check() != 0)
    #expect(try fm.destinationOfSymbolicLink(atPath: endpoint.path) == "absent")
    let capture = TrialDiagnostic()
    try capture.write(Data("pomar-step=socket-agent\n".utf8))
    let value = try #require(JSONSerialization.jsonObject(with: capture.summary("trial-prepare", exit: 1)) as? [String: Any])
    #expect(value["reason"] as? String == "socket-agent")
}

@Test func bootRecordRequiresAllStagesAndOmitsPrivateFields() throws {
    typealias Trial = AgentEnvironment.RustTrial
    let fm = FileManager.default
    let dir = fm.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try fm.createDirectory(at: dir, withIntermediateDirectories: false)
    defer { try? fm.removeItem(at: dir) }
    var o = agentOptions()
    o.directory = dir.path
    o.agent = "claude"
    let trial = Trial(options: o, disposable: true, guestd: "/unused", launcher: "/unused",
                      launcherSHA256: "", scratchRoot: dir.path, baseSHA256: "", keepFailedScratch: false)
    var t: [String: UInt64] = ["start": Trial.now() - 1, "mode": 1, "cloned": 2, "copied": 0,
        "seed_check": 1, "store_clone": 1, "rootfs_clone": 1, "vz_create_start": 1,
        "guest_setup": 1, "extra": 77, "manager_init": 3]
    #expect(throws: (any Error).self) { try trial.saveBoot(t) }
    t["guestd_ready"] = 1
    try trial.saveBoot(t)
    let data = try Data(contentsOf: dir.appendingPathComponent("boot.json"))
    let row = try #require(JSONSerialization.jsonObject(with: data) as? [String: Any])
    #expect(row["incarnation"] as? String == o.incarnation)
    #expect(row["extra"] == nil)
    #expect(row["start"] == nil)
    #expect(row["cloned"] as? Int == 2)
    #expect(row["manager_init"] as? Int == 3)
    #expect(row["image_lookup"] == nil)
    #expect((row["total_boot_to_ready"] as? Int ?? 0) > 0)
    #expect(throws: (any Error).self) { try trial.saveBoot(t) }
}

@Test func physicalScratchMatchesRustCanonicalSpelling() throws {
    typealias Trial = AgentEnvironment.RustTrial
    let name = "pomar-" + UUID().uuidString
    let root = ProcessInfo.processInfo.environment["POMAR_TEST_TMP_ROOT"] ?? FileManager.default.temporaryDirectory.path
    let path = try Trial.physical(root) + "/" + name
    let alias = path + "-alias"
    try FileManager.default.createDirectory(atPath: path, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
    defer { try? FileManager.default.removeItem(atPath: path) }
    try Trial.privateDirectory(path)
    try Trial.location(path, environment: [:])
    try FileManager.default.createSymbolicLink(atPath: alias, withDestinationPath: path)
    defer { try? FileManager.default.removeItem(atPath: alias) }
    #expect(try Trial.physical(alias) == path)
    #expect(throws: (any Error).self) { try Trial.privateDirectory(alias) }
    #expect(throws: (any Error).self) { try Trial.location(path, environment: ["POMAR_ROOT": alias + "/future"]) }
}

@Test func retainedDiskIsPinnedOutsideIncarnation() throws {
    var o = agentOptions()
    o.environment = "seat-demo"
    o.requireRetainedDisk = true
    o.directory = "/fixture/demo/retained/demo/" + o.incarnation
    o.rootfs = "/fixture/demo/retained/demo/workspace.ext4"
    o.controlSocket = o.directory + "/agent.sock"
    o.egressSocket = o.directory + "/egress.sock"
    o.mailSocket = nil
    #expect(AgentEnvironment.validVM(o, trial: false, retained: true))
    #expect(!AgentEnvironment.validVM(o, trial: true))
    o.requireRetainedDisk = false
    #expect(!AgentEnvironment.validVM(o, trial: false, retained: true))
    #expect(!AgentEnvironment.retainedPrepare.contains("/work"))
    #expect(AgentEnvironment.installOnce("true").contains("seat-installed"))
}

@Test func ciSpecBoundsAndReservedReceipt() {
    typealias Job = AgentEnvironment.RustTrial.CIJob
    #expect(Job(argv: ["make","test"], outputs: ["ok.txt"], seconds: 60).valid)
    #expect(!Job(argv: ["true"], outputs: ["CI.json"], seconds: 1).valid)
    #expect(!Job(argv: [], outputs: [], seconds: 1).valid)
    #expect(!Job(argv: ["true"], outputs: ["../a"], seconds: 1).valid)
    #expect(!Job(argv: ["true"], outputs: [], seconds: 3601).valid)
}

@Test func headlessSocketAndPatchPaths() {
    typealias Trial = AgentEnvironment.RustTrial
    var trial = Trial(options: agentOptions(), disposable: false, guestd: "/unused", launcher: "/unused",
                      launcherSHA256: "", scratchRoot: "/unused", baseSHA256: "", keepFailedScratch: false)
    #expect(trial.healthScript(Trial.health) == Trial.health)
    trial.rpc = true
    let health = trial.healthScript(Trial.pollHealth)
    #expect(health.contains("/run/pomar-rpc.sock"))
    #expect(health.contains("1000:1000:600"))
    #expect(!health.contains(Trial.agentSocket))
    #expect(Trial.patchName("patch-0123456789abcdef"))
    #expect(!Trial.patchName("patch-0123456789abcde/"))
    #expect(!Trial.patchName("patch-$(whoami)"))
}

@Test func headlessInstallIsVendorAndDigestScoped() {
    let digest = String(repeating: "a", count: 64)
    let script = AgentEnvironment.installVendor("true", agent: "agy", digest: digest)
    #expect(script.contains("installed-agy"))
    #expect(script.contains(digest))
    #expect(!script.contains("git checkout"))
    #expect(AgentEnvironment.installVendor("true", agent: "bad", digest: digest) == "exit 1")
}

@Test func trustedAncestorAndPrivateChildHaveDifferentModes() throws {
    typealias Trial = AgentEnvironment.RustTrial
    let base = ProcessInfo.processInfo.environment["POMAR_TEST_TMP_ROOT"] ?? FileManager.default.temporaryDirectory.path
    let parent = try Trial.physical(base) + "/p19-" + UUID().uuidString
    let child = parent + "/test"
    let fm = FileManager.default
    try fm.createDirectory(atPath: parent, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
    defer { try? fm.removeItem(atPath: parent) }
    try fm.createDirectory(atPath: child, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
    try Trial.location(child, environment: [:])
    try fm.createSymbolicLink(atPath: parent + "/alias", withDestinationPath: child)
    #expect(throws: (any Error).self) { try Trial.trustedScratchParent(parent + "/alias") }
    #expect(throws: (any Error).self) { try Trial.location(child, environment: ["POMAR_HOME": parent + "/alias"]) }
    #expect(throws: (any Error).self) { try Trial.location(child + "/../test", environment: [:]) }
    #expect(chmod(parent, 0o755) == 0)
    try Trial.trustedScratchParent(parent)
    try Trial.privateDirectory(child)
    #expect(throws: (any Error).self) { try Trial.privateDirectory(parent) }
    #expect(chmod(parent, 0o775) == 0)
    #expect(throws: (any Error).self) { try Trial.trustedScratchParent(parent) }
    #expect(chmod(parent, 0o700) == 0)
    for forbidden in ["/Users/Shared", "/Users/Shared/zeo/jobs", "/Users/Shared/zeo/state", "/Users/Shared/zeo/tmp"] {
        #expect(throws: (any Error).self) { try Trial.location(forbidden, environment: [:]) }
    }
}

@Test func healthFailureNamesTheCheckThatFailed() throws {
    let script = AgentEnvironment.RustTrial.health
    for label in ["health-socket", "health-proxy", "health-supervisor"] {
        #expect(script.contains("echo pomar-step=" + label + " >&2"))
        #expect(TrialDiagnostic.labels.contains(label))
        let capture = TrialDiagnostic()
        try capture.write(Data("pomar-step=health-socket\npomar-step=\(label)\n".utf8))
        let value = try #require(JSONSerialization.jsonObject(
            with: capture.summary("trial-health-8", exit: 1, timedOut: false)) as? [String: Any])
        #expect(value["reason"] as? String == label)
        #expect(value["stage"] as? String == "trial-health")
    }
}

@Test func trialDiagnosticReportsTheReapedSupervisorAsNumbers() throws {
    func process(_ lines: String) throws -> [String: Int]? {
        let capture = TrialDiagnostic()
        try capture.write(Data(("pomar-step=health-socket\n" + lines).utf8))
        let value = try #require(JSONSerialization.jsonObject(
            with: capture.summary("trial-health-8", exit: 1)) as? [String: Any])
        #expect(value["reason"] as? String == "health-socket")
        #expect(value["detail"] as? String == "failed")
        return value["process"] as? [String: Int]
    }
    #expect(try process("pomar-exit=1,-1,2048,0,1,0\n") == [
        "exit_code": 1, "max_rss_kib": 2048, "oom_kill_before": 0, "oom_kill_after": 1,
        "terminated_by_launcher": 0])
    #expect(try process("pomar-exit=-1,9,-1,-1,-1,1\n") == ["signal": 9, "terminated_by_launcher": 1])
    for bad in ["", "pomar-exit=1,2,3\n", "pomar-exit=SECRET,-1,1,1,1,0\n", "pomar-exit=999,-1,1,1,1,0\n",
                "pomar-exit=1,-1,1,1,1,-1\n", "pomar-exit=1,-1,1,1,1,0,7\n"] {
        #expect(try process(bad) == nil)
    }
}

@Test func firstTrialDiagnosisIsKept() throws {
    typealias Trial = AgentEnvironment.RustTrial
    let fm = FileManager.default
    let dir = fm.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try fm.createDirectory(at: dir, withIntermediateDirectories: false)
    defer { try? fm.removeItem(at: dir) }
    let file = dir.appendingPathComponent("diagnostic.json")
    Trial.keep(Data("cleanup".utf8), from: "clear-trial.json", in: dir.path)
    let patch = "patch-0123456789abcdef"
    #expect(Trial.patchName(patch))
    Trial.keep(Data("diff".utf8), from: patch, in: dir.path)
    Trial.keep(Data("cleanup".utf8), from: "clear-" + patch, in: dir.path)
    #expect(!fm.fileExists(atPath: file.path))
    Trial.keep(Data("first".utf8), from: "trial-health-8", in: dir.path)
    Trial.keep(Data("later".utf8), from: "trial-stop", in: dir.path)
    #expect(try String(contentsOf: file, encoding: .utf8) == "first")
}

@Test func failingCheckWaitsForTheSupervisorRecord() throws {
    typealias Trial = AgentEnvironment.RustTrial
    let fm = FileManager.default
    let dir = fm.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try fm.createDirectory(at: dir, withIntermediateDirectories: false)
    defer { try? fm.removeItem(at: dir) }
    let record = dir.appendingPathComponent("exit").path
    let trap = Trial.showExit.replacingOccurrences(of: "/run/pomar/exit", with: record)

    // A health check that fails at once, run as the host runs it.
    func check(exit status: Int, meanwhile: () throws -> Void = {}) throws -> (Int32, [String: Any]) {
        let job = Process()
        let pipe = Pipe()
        job.executableURL = URL(fileURLWithPath: "/bin/sh")
        job.arguments = ["-ec", "trap '\(trap)' EXIT\necho pomar-step=health-supervisor >&2\nexit \(status)"]
        job.standardError = pipe
        try job.run()
        try meanwhile()
        let capture = TrialDiagnostic()
        try capture.write(pipe.fileHandleForReading.readDataToEndOfFile())
        job.waitUntilExit()
        let data = capture.summary("trial-health-8", exit: Int(job.terminationStatus))
        return (job.terminationStatus, try #require(JSONSerialization.jsonObject(with: data) as? [String: Any]))
    }

    for passing in [0, 42] {
        let (status, value) = try check(exit: passing)
        #expect(status == Int32(passing))
        #expect(value["process"] == nil)
    }
    let (missing, without) = try check(exit: 1)
    #expect(missing == 1)
    #expect(without["process"] as? [String: Int] == ["unavailable": 1])
    let (failed, with) = try check(exit: 1) {
        Thread.sleep(forTimeInterval: 0.5)
        try Data("pomar-exit=1,-1,2048,0,1,0\n".utf8).write(to: URL(fileURLWithPath: record), options: .atomic)
    }
    #expect(failed == 1)
    #expect(with["reason"] as? String == "health-supervisor")
    #expect((with["process"] as? [String: Int])?["oom_kill_after"] == 1)
}
