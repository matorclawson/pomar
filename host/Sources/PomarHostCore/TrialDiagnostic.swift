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
    // The launcher's record of the supervisor it reaped: six bounded integers, -1 where unavailable.
    // `unavailable` when a failing check waited for the record and there was none.
    private static func process(_ line: Substring) -> [String: Int]? {
        if line == "pomar-exit=unavailable" { return ["unavailable": 1] }
        let parts = line.dropFirst("pomar-exit=".count).split(separator: ",", omittingEmptySubsequences: false)
        let limits = [255, 128, 1 << 53, 1 << 53, 1 << 53, 1]
        let numbers = parts.compactMap { Int($0) }
        guard parts.count == limits.count, numbers.count == limits.count,
              zip(numbers, limits).allSatisfy({ $0 >= -1 && $0 <= $1 }), numbers[5] >= 0 else { return nil }
        let names = ["exit_code", "signal", "max_rss_kib", "oom_kill_before", "oom_kill_after", "terminated_by_launcher"]
        return Dictionary(uniqueKeysWithValues: zip(names, numbers).filter { $0.1 >= 0 })
    }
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
        var record: [String: Any] = ["stage": name, "reason": reason, "exit": exit, "detail": detail]
        if let process = lines.last(where: { $0.hasPrefix("pomar-exit=") }).flatMap(Self.process) {
            record["process"] = process
        }
        return (try? JSONSerialization.data(withJSONObject: record, options: [.sortedKeys])) ?? Data()
    }
}
