import Foundation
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
    let m = DirectoryMount(source: "/unused", destination: "/mnt/data", readOnly: true,
                           allowGitWrite: false, device: 1, inode: 2)
    for (line, allowed) in [
        ("share /mnt/data virtiofs ro,nosuid,nodev,noexec 0 0", true),
        ("share /mnt/data virtiofs rw,nosuid,nodev,noexec 0 0", false),
        ("share /mnt/data virtiofs ro,nosuid,nodev 0 0", false),
        ("share /mnt/data tmpfs ro,nosuid,nodev,noexec 0 0", false),
        ("share /mnt/other virtiofs ro,nosuid,nodev,noexec 0 0", false)
    ] {
        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: "/bin/sh")
        let script = m.guestCheck.replacingOccurrences(of: "< /proc/mounts", with: "<<'END'\n" + line + "\nEND")
        proc.arguments = ["-ec", script]
        proc.standardError = FileHandle.nullDevice
        try proc.run()
        proc.waitUntilExit()
        #expect((proc.terminationStatus == 0) == allowed)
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
