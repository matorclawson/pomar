import Foundation
import Containerization
import Testing
@testable import PomarHostCore

@Test func shareAdmissionAndIdentity() throws {
    let fm = FileManager.default
    let home = fm.homeDirectoryForCurrentUser.resolvingSymlinksInPath().path
    let root = home + "/pomar-share-" + UUID().uuidString
    let path = root + "/data"
    func make(_ p: String) throws {
        try fm.createDirectory(atPath: p, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
    }
    try make(root)
    defer { try? fm.removeItem(atPath: root) }
    try make(path)
    let attributes = try fm.attributesOfItem(atPath: path)
    let device = try #require(attributes[.systemNumber] as? NSNumber)
    let inode = try #require(attributes[.systemFileNumber] as? NSNumber)
    func share(_ p: String, _ ro: Bool = true, _ git: Bool = false, _ dst: String = "/mnt/data") -> DirectoryMount {
        DirectoryMount(source: p, destination: dst, readOnly: ro, allowGitWrite: git,
                       device: device.uint64Value, inode: inode.uint64Value)
    }
    func check(_ m: DirectoryMount, _ deny: [String] = []) throws {
        try DirectoryMount.validate([m], home: home, protected: deny)
    }
    try check(share(path))
    try check(share(path, false))
    #expect(share(path).flags == ["ro", "nosuid", "nodev", "noexec"])
    #expect(share(path, false).flags.first == "rw")
    #expect(throws: (any Error).self) { try check(share(path), [root]) }
    #expect(throws: (any Error).self) { try check(share(path), [path + "/seed"]) }
    #expect(throws: (any Error).self) { try check(share(path + "/../data")) }
    #expect(throws: (any Error).self) { try check(share(path, true, false, "/work")) }
    try fm.createSymbolicLink(atPath: root + "/alias", withDestinationPath: path)
    #expect(throws: (any Error).self) { try check(share(root + "/alias")) }
    try fm.setAttributes([.posixPermissions: 0o777], ofItemAtPath: path)
    #expect(throws: (any Error).self) { try check(share(path)) }
    try fm.setAttributes([.posixPermissions: 0o700], ofItemAtPath: path)
    for name in [".ssh", ".claude", ".gemini", "workspace.ext4"] {
        try make(path + "/" + name)
        #expect(throws: (any Error).self) { try check(share(path)) }
        try fm.removeItem(atPath: path + "/" + name)
    }
    try make(path + "/.git")
    #expect(throws: (any Error).self) { try check(share(path, false)) }
    try check(share(path, false, true))
    try make(path + "/.git/hooks")
    #expect(throws: (any Error).self) { try check(share(path, false, true)) }
    try fm.moveItem(atPath: path, toPath: root + "/old")
    try make(path)
    #expect(throws: (any Error).self) { try check(share(path)) }
}

@Test func guestShareFlagsFailClosed() throws {
    func run(_ script: String, _ line: String) throws -> Bool {
        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: "/bin/sh")
        proc.arguments = ["-ec", script.replacingOccurrences(of: "< /proc/mounts", with: "<<'END'\n" + line + "\nEND")]
        proc.standardError = FileHandle.nullDevice
        try proc.run()
        proc.waitUntilExit()
        return proc.terminationStatus == 0
    }
    // The verifier loop is run directly (never the remount) for both modes.
    for readOnly in [true, false] {
        let m = DirectoryMount(source: "/unused", destination: "/mnt/data", readOnly: readOnly,
                               allowGitWrite: false, device: 1, inode: 2)
        let mode = readOnly ? "ro" : "rw", other = readOnly ? "rw" : "ro"
        for (line, allowed) in [
            ("share /mnt/data virtiofs \(mode),nosuid,nodev,noexec 0 0", true),
            ("share /mnt/data virtiofs \(mode),relatime,nosuid,nodev,noexec 0 0", true),
            ("share /mnt/data virtiofs \(other),nosuid,nodev,noexec 0 0", false),
            ("share /mnt/data virtiofs \(mode),nodev,noexec 0 0", false),
            ("share /mnt/data virtiofs \(mode),nosuid,noexec 0 0", false),
            ("share /mnt/data virtiofs \(mode),nosuid,nodev 0 0", false),
            ("share /mnt/data virtiofs \(mode),relatime 0 0", false),
            ("share /mnt/data tmpfs \(mode),nosuid,nodev,noexec 0 0", false),
            ("share /mnt/other virtiofs \(mode),nosuid,nodev,noexec 0 0", false)
        ] {
            #expect(try run(m.guestVerify, line) == allowed, "\(line)")
        }
    }
}

@Test func writableShareIsRemountedWithAllFlags() throws {
    let rw = DirectoryMount(source: "/unused", destination: "/mnt/rwdata", readOnly: false,
                            allowGitWrite: false, device: 1, inode: 2)
    let ro = DirectoryMount(source: "/unused", destination: "/mnt/rodata", readOnly: true,
                            allowGitWrite: false, device: 1, inode: 2)
    #expect(rw.guestRemount == "mount -o remount,rw,nosuid,nodev,noexec \"/mnt/rwdata\" || exit 1")
    #expect(ro.guestRemount.isEmpty)
    // Order: presence, then remount, then the verifier re-reads /proc/mounts.
    let script = rw.guestCheck
    let present = try #require(script.range(of: "pomar-step=mount"))
    let remount = try #require(script.range(of: "mount -o remount,rw,nosuid,nodev,noexec"))
    let verify = try #require(script.range(of: "case ,$opts, in *,rw,*)"))
    #expect(present.lowerBound < remount.lowerBound && remount.lowerBound < verify.lowerBound)
    #expect(script.components(separatedBy: "< /proc/mounts").count == 3)
    // A read-only share is never remounted; its check is only the two reads.
    #expect(!ro.guestCheck.contains("remount"))
    // A missing, doubled or non-virtiofs destination fails before the remount.
    for line in ["share /mnt/other virtiofs rw 0 0", "share /mnt/rwdata tmpfs rw 0 0"] {
        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: "/bin/sh")
        proc.arguments = ["-ec", rw.guestCheck.replacingOccurrences(of: "< /proc/mounts", with: "<<'END'\n" + line + "\nEND")]
        proc.standardError = FileHandle.nullDevice
        try proc.run()
        proc.waitUntilExit()
        #expect(proc.terminationStatus != 0)
    }
}

@Test func shareAdmissionRejectsProductionState() throws {
    let fm = FileManager.default
    let home = fm.homeDirectoryForCurrentUser.resolvingSymlinksInPath().path
    let zeo = home + "/pomar-zeo-" + UUID().uuidString
    let real = home + "/pomar-real-" + UUID().uuidString
    try fm.createDirectory(atPath: real + "/state", withIntermediateDirectories: true)
    try fm.createSymbolicLink(atPath: zeo, withDestinationPath: real)
    defer { try? fm.removeItem(atPath: zeo); try? fm.removeItem(atPath: real) }
    let roots = try AgentEnvironment.RustTrial.productionRoots(home: home, environment: ["ZEO_ROOT": zeo])
    // Both the configured and the canonical spelling of a missing root.
    #expect(roots.contains(zeo + "/state/pomar"))
    #expect(roots.contains(real + "/state/pomar"))
    #expect(roots.contains(home + "/.pomar"))
    for moved in ["Library/Application Support/ac.zeo.pomar", "Library/Logs/ac.zeo/pomar", ".config/ac.zeo/pomar"] {
        #expect(roots.contains(home + "/" + moved))
    }
    let attributes = try fm.attributesOfItem(atPath: real)
    let device = try #require(attributes[.systemNumber] as? NSNumber)
    let inode = try #require(attributes[.systemFileNumber] as? NSNumber)
    func share(_ p: String) -> DirectoryMount {
        DirectoryMount(source: p, destination: "/mnt/data", readOnly: true, allowGitWrite: false,
                       device: device.uint64Value, inode: inode.uint64Value)
    }
    try fm.createDirectory(atPath: real + "/state/pomar", withIntermediateDirectories: false,
                           attributes: [.posixPermissions: 0o700])
    #expect(throws: (any Error).self) {
        try DirectoryMount.validate([share(real + "/state/pomar")], home: home, protected: roots)
    }
    #expect(throws: (any Error).self) {
        try DirectoryMount.validate([share(real + "/state")], home: home, protected: roots)
    }
    try DirectoryMount.validate([share(real)], home: home, protected: [])
}

@Test func sysAdminIsScopedToTheShareCheckExec() throws {
    let caps = try #require(AgentEnvironment.RustTrial.commandCapabilities(for: "share-check"))
    #expect(caps.effective.contains(.sysAdmin) && caps.permitted.contains(.sysAdmin)
            && caps.bounding.contains(.sysAdmin))
    // Never inheritable or ambient, so nothing the check starts can keep it.
    #expect(!caps.inheritable.contains(.sysAdmin) && !caps.ambient.contains(.sysAdmin))
    // Everything else the default set grants is unchanged.
    let base = LinuxCapabilities.defaultOCICapabilities
    #expect(caps.effective.filter { $0 != .sysAdmin } == base.effective)
    // Every other command the host runs through this helper keeps the default.
    for name in ["ci-setup", "ci-cancel", "retained-prepare", "agent-setup", "trial-prepare",
                 "trial-ready", "trial-stop", "trial-health-0", "trial-health-7", "share-check-2",
                 "Share-check", "", "trial-supervisor"] {
        #expect(AgentEnvironment.RustTrial.commandCapabilities(for: name) == nil, "\(name)")
    }
}
