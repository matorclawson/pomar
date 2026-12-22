import Foundation
#if canImport(Darwin)
import Darwin
#else
import Glibc
#endif

/// Identity comes from the reviewed seat profile, never from a guest request.
public struct DirectoryMount: Codable, Sendable, Equatable {
    public let source: String
    public let destination: String
    public let readOnly: Bool
    public let allowGitWrite: Bool
    public let device: UInt64
    public let inode: UInt64

    var flags: [String] { [readOnly ? "ro" : "rw", "nosuid", "nodev", "noexec"] }

    // Only the validated slug and fixed flags are interpolated.
    //
    // Apple's guest mount applies nosuid, nodev and noexec to a read-only
    // virtiofs share but not to a writable one (live canary, Containerization
    // 0.45.0). The check runs as guest root before the worker starts, so a
    // writable share is remounted with all three flags and then re-read.
    var guestVerify: String {
        let checks = flags.map { "case ,$opts, in *,\($0),*) ;; *) exit 1 ;; esac" }.joined(separator: "\n")
        return """
        seen=0
        while read -r src dst fs opts rest; do
            [ "$dst" = "\(destination)" ] || continue
            [ "$fs" = virtiofs ] && [ "$seen" = 0 ] || exit 1
            \(checks)
            seen=1
        done < /proc/mounts
        [ "$seen" = 1 ] || exit 1
        """
    }

    // Empty for a read-only share, which Apple already mounts with the flags.
    var guestRemount: String {
        readOnly ? "" : "mount -o remount,rw,nosuid,nodev,noexec \"\(destination)\" || exit 1"
    }

    var guestCheck: String {
        // A share that is missing, doubled or not virtiofs fails before any remount.
        let present = """
        seen=0
        while read -r src dst fs opts rest; do
            [ "$dst" = "\(destination)" ] || continue
            [ "$fs" = virtiofs ] && [ "$seen" = 0 ] || exit 1
            seen=1
        done < /proc/mounts
        [ "$seen" = 1 ] || exit 1
        """
        return (["echo pomar-step=mount >&2", present]
            + (readOnly ? [] : ["echo pomar-step=remount >&2", guestRemount])
            + [guestVerify]).joined(separator: "\n")
    }

    private static var denied: CocoaError { CocoaError(.fileReadNoPermission) }
    private static let markers = ["sessions.sock", "sessions", "seats", "environments", "workspace.ext4",
        "manager.sock", "seat.lock", "sessions.lock", "agent.sock", "seat.json", "agent-host.sock",
        "live-seats", "venue.json", ".pomar-disposable-trial"]
    private static let secrets = Set(markers + [".ssh", ".gnupg", ".aws", ".kube", ".docker",
        ".netrc", ".npmrc", ".pypirc", ".claude", ".codex", ".gemini", ".pomar"])

    private static func clean(_ path: String) throws {
        var previous = ""
        for item in path.lowercased().split(separator: "/") {
            let part = String(item)
            guard !secrets.contains(part),
                  ![".config/gcloud", ".config/gh", "library/keychains", "library/application support",
                    ".git/hooks"].contains(previous + "/" + part),
                  !(previous == ".cargo" && part.hasPrefix("credentials")) else { throw denied }
            previous = part
        }
    }

    private static func overlaps(_ a: String, _ b: String) -> Bool {
        let x = a.lowercased(), y = b.lowercased()
        return x == "/" || y == "/" || x == y || x.hasPrefix(y + "/") || y.hasPrefix(x + "/")
    }

    private static func physical(_ path: String) throws -> String {
        guard !path.utf8.contains(0), let ptr = realpath(path, nil) else { throw denied }
        defer { free(ptr) }
        return String(cString: ptr)
    }

    private func scan(_ path: String, depth: Int, left: inout Int) throws {
        guard depth <= 64 else { throw Self.denied }
        for name in try FileManager.default.contentsOfDirectory(atPath: path) {
            left -= 1
            let child = path + "/" + name
            try Self.clean(child)
            var st = stat()
            guard left >= 0, readOnly || allowGitWrite || name.lowercased() != ".git",
                  lstat(child, &st) == 0, UInt64(truncatingIfNeeded: st.st_dev) == device
            else { throw Self.denied }
            if st.st_mode & 0o170000 == 0o040000 {
                try scan(child, depth: depth + 1, left: &left)
            } else {
                guard st.st_mode & 0o170000 == 0o100000, st.st_nlink == 1 else { throw Self.denied }
            }
        }
    }

    static func validate(_ mounts: [Self], home: String, protected: [String]) throws {
        guard mounts.count <= 8 else { throw denied }
        let home = try physical(home)
        var destinations = Set<String>()
        var sources = [String]()
        for m in mounts {
            let p = m.source
            let parts = p.split(separator: "/")
            let slug = m.destination.dropFirst(5)
            guard m.destination.hasPrefix("/mnt/"), (1...32).contains(slug.utf8.count),
                  slug.first != "-", slug.first != "_",
                  slug.utf8.allSatisfy({ (97...122).contains($0) || (48...57).contains($0) || $0 == 45 || $0 == 95 }),
                  destinations.insert(m.destination).inserted,
                  p.hasPrefix("/"), !p.contains("\\"), p.rangeOfCharacter(from: .controlCharacters) == nil,
                  try physical(p).utf8.elementsEqual(p.utf8),
                  (home != "/" && p.hasPrefix(home + "/")) || (parts.count >= 3 && parts.first == "Volumes"),
                  p != home, !home.hasPrefix(p + "/"),
                  !(protected + sources + ["/System", "/Library", "/Applications", "/etc", "/private/etc",
                      "/var", "/private/var", "/tmp", "/private/tmp", "/Users/Shared"]).contains(where: { overlaps(p, $0) })
            else { throw denied }
            try clean(p)
            var parent = p
            var st = stat()
            while parent != "/" {
                for marker in markers {
                    guard lstat(parent + "/" + marker, &st) != 0, errno == ENOENT else { throw denied }
                }
                if !m.readOnly && !m.allowGitWrite && parent != home {
                    guard lstat(parent + "/.git", &st) != 0, errno == ENOENT else { throw denied }
                }
                parent = (parent as NSString).deletingLastPathComponent
            }
            guard lstat(p, &st) == 0, st.st_uid == geteuid(), st.st_mode & 0o170022 == 0o040000,
                  UInt64(truncatingIfNeeded: st.st_dev) == m.device, UInt64(st.st_ino) == m.inode
            else { throw denied }
            var budget = 100_000
            try m.scan(p, depth: 0, left: &budget)
            guard lstat(p, &st) == 0, st.st_uid == geteuid(), st.st_mode & 0o170022 == 0o040000,
                  UInt64(truncatingIfNeeded: st.st_dev) == m.device, UInt64(st.st_ino) == m.inode,
                  try physical(p).utf8.elementsEqual(p.utf8) else { throw denied }
            sources.append(p)
        }
    }
}
