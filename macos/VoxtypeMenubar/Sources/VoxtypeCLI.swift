import Foundation

struct EngineMenuItem: Decodable, Identifiable, Equatable {
    let name: String
    let displayName: String
    let compiled: Bool
    let active: Bool

    var id: String { name }

    enum CodingKeys: String, CodingKey {
        case name
        case displayName = "display_name"
        case compiled
        case active
    }
}

/// Helper to run voxtype CLI commands
enum VoxtypeCLI {
    /// Path to voxtype binary
    static var binaryPath: String {
        // First try the app bundle location (works for both VoxtypeMenubar.app and VoxtypeSetup.app)
        let bundlePath = Bundle.main.bundlePath
        let parentDir = (bundlePath as NSString).deletingLastPathComponent
        let siblingBin = (parentDir as NSString).appendingPathComponent("voxtype-bin")
        if FileManager.default.fileExists(atPath: siblingBin) {
            return siblingBin
        }

        let siblingBinaryPath = (parentDir as NSString).appendingPathComponent("Voxtype.app/Contents/MacOS/voxtype-bin")
        if FileManager.default.fileExists(atPath: siblingBinaryPath) {
            return siblingBinaryPath
        }

        // Try /Applications
        let applicationsBinPath = "/Applications/Voxtype.app/Contents/MacOS/voxtype-bin"
        if FileManager.default.fileExists(atPath: applicationsBinPath) {
            return applicationsBinPath
        }
        let applicationsPath = "/Applications/Voxtype.app/Contents/MacOS/voxtype"
        if FileManager.default.fileExists(atPath: applicationsPath) {
            return applicationsPath
        }

        // Try homebrew symlink
        let homebrewPath = "/opt/homebrew/bin/voxtype"
        if FileManager.default.fileExists(atPath: homebrewPath) {
            return homebrewPath
        }

        // Try ~/.local/bin
        let localBinPath = NSHomeDirectory() + "/.local/bin/voxtype"
        if FileManager.default.fileExists(atPath: localBinPath) {
            return localBinPath
        }

        // Fallback to PATH
        return "voxtype"
    }

    /// Run a voxtype command
    @discardableResult
    static func run(_ arguments: [String], wait: Bool = true) -> (output: String, success: Bool) {
        let task = Process()
        task.launchPath = binaryPath
        task.arguments = arguments

        let pipe = Pipe()
        task.standardOutput = pipe
        task.standardError = pipe

        do {
            try task.run()

            if wait {
                task.waitUntilExit()
                let data = pipe.fileHandleForReading.readDataToEndOfFile()
                let output = String(data: data, encoding: .utf8) ?? ""
                return (output, task.terminationStatus == 0)
            } else {
                return ("", true)
            }
        } catch {
            return ("Error: \(error.localizedDescription)", false)
        }
    }

    /// Get daemon status
    static func getStatus() -> String {
        let result = run(["status"])
        return result.output.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// Check if daemon is running
    static func isDaemonRunning() -> Bool {
        let result = run(["status"])
        let status = result.output.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return status == "idle" || status == "recording" || status == "transcribing"
    }

    /// Engines compiled into the voxtype binary, with active status.
    static func compiledEngines() -> [EngineMenuItem] {
        let result = run(["info", "engines", "--json"])
        if result.success,
           let data = result.output.data(using: .utf8),
           let decoded = try? JSONDecoder().decode([EngineMenuItem].self, from: data)
        {
            let compiled = decoded.filter { $0.compiled }
            if !compiled.isEmpty {
                return compiled
            }
        }
        return [
            EngineMenuItem(name: "whisper", displayName: "Whisper", compiled: true, active: false)
        ]
    }
}
