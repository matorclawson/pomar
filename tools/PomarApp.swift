import SwiftUI
import AppKit

@main struct PomarApp: App {
    var body: some Scene {
        Window("Pomar", id: "status") { VenuePanel() }
            .windowResizability(.contentSize)
    }
}

struct VenuePanel: View {
    @State private var venue = ""
    @State private var message = "Choose a local venue to inspect its resource usage."
    @State private var busy = false
    private var cli: URL { Bundle.main.resourceURL!.appendingPathComponent("kit/pomar") }
    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack {
                Image(systemName: "shippingbox.fill").font(.largeTitle).foregroundStyle(.green)
                Text("Pomar").font(.title.bold())
                Spacer()
                Text("Slice 19").foregroundStyle(.secondary)
            }
            Text(venue.isEmpty ? "Local venue" : venue).lineLimit(1).truncationMode(.middle)
            Text(message).monospacedDigit().frame(maxWidth: .infinity, alignment: .leading)
            HStack {
                Button("Choose venue…") {
                    let dialog = NSOpenPanel()
                    dialog.canChooseDirectories = true
                    dialog.canChooseFiles = false
                    dialog.allowsMultipleSelection = false
                    if dialog.runModal() == .OK, let url = dialog.url {
                        venue = url.path
                        refresh()
                    }
                }
                Button("Refresh") { refresh() }.disabled(venue.isEmpty)
                Spacer()
                Button("Copy CLI path") {
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(cli.path, forType: .string)
                }
            }.disabled(busy)
        }.padding(24).frame(width: 480)
    }
    private func refresh() {
        let executable = cli
        let root = venue
        busy = true
        message = "Reading local status…"
        Task {
            message = await Task.detached { Self.readStatus(executable, root) }.value
            busy = false
        }
    }
    nonisolated static func readStatus(_ executable: URL, _ root: String) -> String {
        let process = Process()
        let pipe = Pipe()
        process.executableURL = executable
        process.arguments = ["status"]
        process.environment = ProcessInfo.processInfo.environment.merging(["POMAR_VENUE": root]) { _, new in new }
        process.standardOutput = pipe
        process.standardError = FileHandle.nullDevice
        do {
            try process.run()
            let bytes = pipe.fileHandleForReading.readDataToEndOfFile()
            process.waitUntilExit()
            guard process.terminationStatus == 0,
                  let data = try JSONSerialization.jsonObject(with: bytes) as? [String: Any],
                  let count = (data["objects"] as? [String: Any])?.count,
                  let size = data["physical_disk_bytes"] as? Int64,
                  let reserve = data["headroom_bytes"] as? Int64 else { return "Venue unavailable." }
            let state = data["healthy"] as? Bool == true ? "Healthy" : "Needs attention"
            return "\(state) · \(count) objects\nSeats and CI · \(size / 1048576) MiB allocated · \(reserve / 1048576) MiB reserved for growth"
        } catch { return "Could not read local status." }
    }
}
