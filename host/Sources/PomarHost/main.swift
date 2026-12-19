import Foundation
import PomarHostCore

func fail(_ message: String, code: Int32 = 1) -> Never {
    FileHandle.standardError.write(Data((message + "\n").utf8))
    exit(code)
}

/// Parses "--name value" pairs; returns nil on a malformed list.
func flags(_ args: ArraySlice<String>) -> [String: String]? {
    var out: [String: String] = [:]
    var it = args.makeIterator()
    while let k = it.next() {
        guard k.hasPrefix("--"), let v = it.next() else { return nil }
        out[String(k.dropFirst(2))] = v
    }
    return out
}

let usage = """
    usage: pomar-host version
           pomar-host probe-vmnet host|shared
           pomar-host extract-kernel --archive A --member M --out O
           pomar-host boot-smoke --store S --kernel K --init REF --init-digest D \\
                                 --image REF --image-digest D --id ID
           pomar-host build-base --store S --image REF --image-digest D --out ROOTFS --size-bytes N \\
                                 [--extra-layers PATH,PATH...]
           pomar-host load-image --store S --layout DIR --manifest D --reference REPO:TAG
           pomar-host key-probe --dir DIR
           pomar-host sample-process --pid PID --samples N
    """

let args = Array(CommandLine.arguments.dropFirst())
switch args.first {
case "version":
    print("pomar-host \(HostInfo.version) containerization \(HostInfo.containerizationVersion)")
case "sample-process":
    guard let f = flags(args.dropFirst()), Set(f.keys) == ["pid", "samples"],
        let pid = f["pid"].flatMap(Int32.init), pid > 0,
        let count = f["samples"].flatMap(Int.init), (1...156).contains(count) else {
        fail("sample-process needs an explicit positive PID and 1...156 samples", code: 2)
    }
    do {
        let first = try ProcessUsage.read(pid: pid)
        for index in 0..<count {
            if index > 0 { try await Task.sleep(for: .seconds(5)) }
            let sample = index == 0 ? first : try ProcessUsage.read(pid: pid)
            guard ProcessUsage.sameProcess(first, sample) else { throw ProcessUsage.Failure.identityChanged }
            FileHandle.standardOutput.write(try JSONEncoder().encode(sample))
            FileHandle.standardOutput.write(Data("\n".utf8))
        }
    } catch { fail("sample-process: observation unavailable or process identity changed") }
case "probe-vmnet" where args.count == 2 && (args[1] == "host" || args[1] == "shared"):
    let r = VmnetProbe.run(hostOnly: args[1] == "host")
    print(r.detail)
    exit(r.ok ? 0 : 1)
case "extract-kernel":
    guard let f = flags(args.dropFirst()), let a = f["archive"], let m = f["member"], let o = f["out"] else {
        fail(usage, code: 2)
    }
    do {
        print("extracted_bytes=\(try KernelExtract.run(archive: a, member: m, out: o))")
    } catch {
        fail("extract-kernel: \(error)")
    }
case "boot-smoke":
    guard let f = flags(args.dropFirst()), let s = f["store"], let k = f["kernel"],
        let ir = f["init"], let id = f["init-digest"], let mr = f["image"], let md = f["image-digest"],
        let cid = f["id"]
    else {
        fail(usage, code: 2)
    }
    let opts = BootSmoke.Options(
        store: s, kernel: k, initRef: ir, initDigest: id, imageRef: mr, imageDigest: md, id: cid,
        command: [
            "/bin/sh", "-c",
            "uname -a; echo '--- /sys/class/net'; ls /sys/class/net; echo '--- /proc/net/dev'; cat /proc/net/dev",
        ])
    // Top-level await. Blocking the main thread on a semaphore here would
    // deadlock: top-level code runs on the main actor, and so would the task.
    do {
        let r = try await BootSmoke.run(opts)
        r.lines.forEach { print($0) }
        exit(r.exitCode == 0 ? 0 : 1)
    } catch {
        fail("boot-smoke: \(error)")
    }
case "agent-environment-holder-diagnostic":
    guard let f = flags(args.dropFirst()), let path = f["config"], getuid() == 0, geteuid() == 0 else { fail("holder diagnostic requires root and --config FILE", code: 2) }
    do {
        let request = try AgentFenceDiagnostic.readRequest(path)
        let evidence = try AgentFenceDiagnostic.run(request)
        FileHandle.standardOutput.write(try JSONEncoder().encode(evidence))
        FileHandle.standardOutput.write(Data("\n".utf8))
    } catch { fail("agent-environment-holder-diagnostic: observation failed") }
case "agent-environment-fence-probe":
    guard let f = flags(args.dropFirst()), let path = f["config"] else { fail("fence probe requires --config FILE", code: 2) }
    do {
        let request = try JSONDecoder().decode(AgentFenceProbe.Request.self, from: Data(contentsOf: URL(fileURLWithPath: path)))
        let evidence = try AgentFenceProbe.run(request)
        FileHandle.standardOutput.write(try JSONEncoder().encode(evidence))
        FileHandle.standardOutput.write(Data("\n".utf8))
    } catch { fail("agent-environment-fence-probe: \(error)") }
case "rust-seat-trial", "rust-seat-retained", "rust-ci":
    guard args.count == 7, args[1] == "-actor", args[2] == "rust-seat", args[3] == "--config", args[4] == "-", args[5] == "--scratch-root"
    else { fail("rust-seat-trial requires the Rust trial owner", code: 2) }
    do {
        let data = FileHandle.standardInput.readDataToEndOfFile()
        let trial = try JSONDecoder().decode(AgentEnvironment.RustTrial.self, from: data)
        guard trial.disposable == (args[0] != "rust-seat-retained"), (trial.ci != nil) == (args[0] == "rust-ci"), trial.scratchRoot == args[6] else { fail("trial root mismatch", code: 2) }
        exit(await AgentEnvironment.runTrial(trial))
    } catch { fail("invalid disposable trial configuration", code: 2) }
case "build-base":
    guard let f = flags(args.dropFirst()), let s = f["store"], let mr = f["image"], let md = f["image-digest"],
        let o = f["out"], let sz = f["size-bytes"].flatMap({ UInt64($0) }),
        let extra = Rootfs.extraLayers(f["extra-layers"])
    else {
        fail(usage, code: 2)
    }
    do {
        let r = try await Rootfs.buildBase(
            store: s, imageRef: mr, imageDigest: md, out: o, sizeInBytes: sz, extraLayers: extra)
        print("extra_layers=\(extra.count)")
        print("arm64_manifest=\(r.arm64Manifest)")
        print("unpack_ms=\(r.ms)")
    } catch {
        fail("build-base: \(error)")
    }
case "load-image":
    guard let f = flags(args.dropFirst()), let s = f["store"], let l = f["layout"], let m = f["manifest"], let n = f["reference"] else {
        fail(usage, code: 2)
    }
    do {
        let r = try await ImageLoad.load(store: s, layout: l, manifest: m, reference: n)
        print("reference=\(r.reference)")
        print("index=\(r.index)")
        print("arm64_manifest=\(m)")
    } catch {
        fail("load-image: \(error)")
    }
case "key-probe":
    guard let f = flags(args.dropFirst()), let d = f["dir"] else {
        fail(usage, code: 2)
    }
    let r = KeyProbe.run(dir: d)
    r.lines.forEach { print($0) }
    exit(r.ok ? 0 : 1)
default:
    fail(usage, code: 2)
}
