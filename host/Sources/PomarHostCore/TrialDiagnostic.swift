import Containerization
import Foundation

// Consume fragmented stderr in memory. Persist only constant stage labels and categories.
final class TrialDiagnostic: Writer, @unchecked Sendable {
    private let lock = NSLock()
    private var bytes = Data()
    static let labels = ["hash-guest","hash-launch","socket-go","socket-egress","socket-agent","mount","link-go",
                         "link-egress","output-dir","stage-dir","supervisor","health","health-socket","health-proxy",
                         "health-supervisor","setup","stop"]
    func write(_ data: Data) throws {
        lock.lock()
        defer { lock.unlock() }
        bytes.append(data.prefix(max(0, 8192 - bytes.count)))
    }
    func close() throws {}
    func summary(_ stage: String, exit: Int, timedOut: Bool = false) -> Data {
        lock.lock()
        defer { lock.unlock() }
        let text = String(decoding: bytes, as: UTF8.self).lowercased()
        let lines = text.split(separator: "\n")
        var reason = stage == "agent-setup" ? "setup" : "unknown"
        for line in lines where line.hasPrefix("pomar-step=") {
            let value = String(line.dropFirst(11))
            if Self.labels.contains(value) { reason = value }
        }
        let detail: String
        if timedOut || exit == 124 { detail = "timeout" }
        else if text.contains("permission denied") || text.contains("operation not permitted") { detail = "permission" }
        else if text.contains("not found") || text.contains("no such file") { detail = "missing" }
        else if text.contains("file exists") { detail = "exists" }
        else if text.contains("checksum") || text.contains("did not match") { detail = "digest" }
        else if text.contains("fatal:") { detail = "git" }
        else { detail = "failed" }
        let allowed = ["share-check","ci-setup","ci-cancel","agent-setup","retained-prepare","seat-refresh","seat-refresh-apply","trial-prepare","trial-ready","trial-stop"]
        let name = allowed.contains(stage) ? stage : "trial-health"
        let record: [String: Any] = ["stage": name, "reason": reason, "exit": exit, "detail": detail]
        return (try? JSONSerialization.data(withJSONObject: record, options: [.sortedKeys])) ?? Data()
    }
}
