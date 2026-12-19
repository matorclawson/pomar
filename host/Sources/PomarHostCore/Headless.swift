import Foundation
import CryptoKit
import Containerization
import Darwin

private struct BundleInput: ReaderStream {
    let bytes: Data
    func stream() -> AsyncStream<Data> {
        AsyncStream { sink in
            for offset in stride(from: 0, to: bytes.count, by: 32768) {
                sink.yield(bytes.subdata(in: offset..<min(bytes.count, offset + 32768)))
            }
            sink.finish()
        }
    }
}

extension AgentEnvironment {
    // Only validated agent names and archive digests enter the marker.
    static func installVendor(_ script: String, agent: String, digest: String) -> String {
        guard ["agy","codex","claude"].contains(agent), digest.utf8.count == 64, digest.allSatisfy({ "0123456789abcdef".contains($0) }) else { return "exit 1" }
        let marker = "/var/lib/pomar-agent/installed-" + agent
        return "set -eu; if [ \"$(cat " + marker + " 2>/dev/null || :)\" != " + digest
            + " ]; then\nrm -rf /opt/pomar-" + agent + "\n" + script
            + "\nprintf '%s' " + digest + " > " + marker + "; fi; test -d /work; test -d /pomar/job"
    }
}

extension AgentEnvironment.RustTrial {
    static let credentialMount = Containerization.Mount.any(type: "tmpfs", source: "tmpfs",
        destination: "/run/pomar-cred", options: ["mode=0700","nosuid","nodev","noexec","size=8m"])

    func healthScript(_ script: String) -> String {
        rpc == true ? script.replacingOccurrences(of: Self.agentSocket, with: "/run/pomar-rpc.sock")
            .replacingOccurrences(of: "0:0:600", with: "1000:1000:600") : script
    }

    func stageCredential(_ vm: LinuxContainer, _ id: String) async throws {
        guard let root = ProcessInfo.processInfo.environment["POMAR_VENUE"],
              !id.isEmpty, id != ".", id != "..", !id.contains("/"), !id.utf8.contains(0)
        else { throw CocoaError(.fileReadNoPermission) }
        let dir = root + "/credentials"
        try Self.privateDirectory(root)
        try Self.privateDirectory(dir)
        let fd = Darwin.open(dir + "/" + id, O_RDONLY | O_CLOEXEC | O_NOFOLLOW | O_NONBLOCK)
        guard fd >= 0 else { throw CocoaError(.fileReadNoPermission) }
        let file = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
        defer { try? file.close() }
        var st = stat()
        guard fstat(fd, &st) == 0, st.st_uid == geteuid(), st.st_nlink == 1,
              st.st_mode & 0o177777 == 0o100600, st.st_size > 0, st.st_size <= 4194304,
              let data = try file.read(upToCount: 4194305), data.count == Int(st.st_size),
              SHA256.hash(data: data).map({ String(format: "%02x", $0) }).joined() == credentialDigest
        else { throw CocoaError(.fileReadNoPermission) }
        let job = try await vm.exec("stage-credential") { config in
            config.arguments = ["/pomar/launch", "--stage", self.options.agent ?? "", String(data.count)]
            config.stdin = BundleInput(bytes: data)
        }
        do {
            try await job.start()
            let status = try await job.wait(timeoutInSeconds: 25)
            guard status.exitCode == 0 else { throw CocoaError(.fileReadCorruptFile) }
            try await job.delete()
        } catch {
            try? await job.kill(.kill)
            try? await job.delete()
            throw error
        }
    }

    static func patchName(_ name: String) -> Bool {
        name.hasPrefix("patch-") && name.utf8.count == 22 &&
            name.dropFirst(6).allSatisfy { "0123456789abcdef".contains($0) }
    }

    func handleDiff(_ vm: LinuxContainer) async {
        let dir = options.directory + "/diff"
        let path = dir + "/request"
        guard access(path, F_OK) == 0, (try? Self.privateDirectory(dir)) != nil,
              let data = try? Data(contentsOf: URL(fileURLWithPath: path)),
              let name = try? JSONDecoder().decode(String.self, from: data),
              Self.patchName(name), unlink(path) == 0 else { return }
        var result = "failed-"
        do {
            try await command(vm, name, "exec /pomar/launch --diff " + name, timeout: 20)
            _ = try await Helper.copyArtifactOutputs(vm, names: [name], to: dir + "/" + name,
                maximum: 8388608, perFile: 8388608, seconds: 15)
            result = "done-"
        } catch { try? FileManager.default.removeItem(atPath: dir + "/" + name) }
        _ = try? await command(vm, "clear-" + name, "rm -f /pomar/outputs/.pomar-stage/" + name, timeout: 4)
        try? Data().write(to: URL(fileURLWithPath: dir + "/" + result + name), options: .withoutOverwriting)
    }
}
