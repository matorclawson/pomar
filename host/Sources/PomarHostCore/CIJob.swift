import Containerization
import Foundation

extension AgentEnvironment.RustTrial {
    public struct CIJob: Decodable, Sendable {
        let argv: [String]
        let outputs: [String]
        let seconds: Int64

        var valid: Bool {
            (1...3600).contains(seconds) && !argv.isEmpty && !argv[0].isEmpty && argv.count <= 128
                && argv.allSatisfy { !$0.utf8.contains(0) } && argv.reduce(0) { $0 + $1.utf8.count } <= 16384
                && Helper.artifactNamesValid(["ci.json"] + outputs)
        }
    }

    func executeCI(_ vm: LinuxContainer, _ spec: CIJob, _ stop: Helper.StopFlag) async throws {
        let o = options
        let cancel = (o.directory as NSString).deletingLastPathComponent + "/cancel"
        try await vm.copyIn(from: URL(fileURLWithPath: guestd), to: URL(fileURLWithPath: "/pomar/guestd"), mode: 0o700)
        try await vm.copyIn(from: URL(fileURLWithPath: launcher), to: URL(fileURLWithPath: "/pomar/launch"), mode: 0o700)
        try await vm.copyIn(from: URL(fileURLWithPath: o.sourceBundle), to: URL(fileURLWithPath: "/pomar/source.bundle"), mode: 0o600)
        // Only previously validated hex digests enter the fixed setup script.
        try await command(vm, "ci-setup", """
            set -eu
            \(Self.verifyRuntimeMount)
            echo '\(Self.guestSHA)  /pomar/guestd' | sha256sum -c -
            echo '\(launcherSHA256)  /pomar/launch' | sha256sum -c -
            echo '\(o.codexArchiveSHA256)  /pomar/source.bundle' | sha256sum -c -
            \(Helper.registerJobUser)
            mkdir -p /pomar/job /pomar/outputs /work
            mkdir -m 0700 /pomar/outputs/.pomar-stage /pomar/out
            git init -q /work
            git -C /work fetch -q /pomar/source.bundle 'refs/heads/*:refs/remotes/origin/*'
            git -C /work -c advice.detachedHead=false checkout -q --detach \(o.sourceSHA)
            test "$(git -C /work rev-parse HEAD)" = \(o.sourceSHA)
            chown -R 1000:1000 /work /pomar/job /pomar/out
            """, timeout: 180)
        let args = ["/pomar/launch","--ci",String(spec.seconds),String(spec.outputs.count)] + spec.outputs + spec.argv
        let job = try await vm.exec("ci-job") { config in config.arguments = args }
        if stop.isSet || FileManager.default.fileExists(atPath: cancel) {
            try await command(vm, "ci-cancel", "touch /run/pomar/cancel")
        }
        try await job.start()
        AgentEnvironment.status(o, "running")
        let deadline = Date().addingTimeInterval(Double(spec.seconds + 15))
        let result = try await CommandWait.run(stopped: {
            stop.isSet || FileManager.default.fileExists(atPath: cancel) || Date() >= deadline
        }, wait: { try await job.wait(timeoutInSeconds: 1).exitCode })
        let code: Int32
        if let result { code = result }
        else {
            try await command(vm, "ci-cancel-final", "touch /run/pomar/cancel")
            code = try await job.wait(timeoutInSeconds: 10).exitCode
        }
        try await job.delete()
        // Preserve the worker report even when the launcher rejected an output.
        // Only exit zero can export requested files. Fail the job after report export.
        AgentEnvironment.status(o, "exporting")
        let names = ["ci.json"] + (code == 0 ? spec.outputs : [])
        _ = try await Helper.copyArtifactOutputs(vm, names: names, to: o.directory + "/export",
            maximum: 16781312, perFile: 8388608, seconds: 60)
        guard code == 0 || code == 10 else { throw CocoaError(.fileReadCorruptFile) }
    }
}
