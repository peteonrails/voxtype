import Foundation
import Combine

/// Monitors voxtype daemon state by watching the state file
class VoxtypeStatusMonitor: ObservableObject {
    @Published var state: VoxtypeState = .stopped
    @Published var daemonRunning: Bool = false

    private var timer: Timer?
    private let stateFilePath = (VoxtypeStatusMonitor.runtimeDir as NSString).appendingPathComponent("state")

    /// Mirrors `Config::runtime_dir()` in the Rust daemon: $XDG_RUNTIME_DIR/voxtype,
    /// else the per-user temp dir. A fixed directory under /tmp is shared by every
    /// account on the Mac, so one user's files would block the others.
    static var runtimeDir: String {
        let base = ProcessInfo.processInfo.environment["XDG_RUNTIME_DIR"] ?? NSTemporaryDirectory()
        return (base as NSString).appendingPathComponent("voxtype")
    }

    var iconName: String {
        switch state {
        case .idle:
            return "mic.fill"
        case .recording:
            return "mic.badge.plus"
        case .transcribing:
            return "ellipsis.circle.fill"
        case .stopped:
            return "mic.slash.fill"
        }
    }

    var statusText: String {
        switch state {
        case .idle:
            return "Ready"
        case .recording:
            return "Recording..."
        case .transcribing:
            return "Transcribing..."
        case .stopped:
            return "Daemon not running"
        }
    }

    init() {
        startMonitoring()
    }

    deinit {
        stopMonitoring()
    }

    func startMonitoring() {
        // Check immediately
        updateState()

        // Then poll every 500ms
        timer = Timer.scheduledTimer(withTimeInterval: 0.5, repeats: true) { [weak self] _ in
            self?.updateState()
        }
    }

    func stopMonitoring() {
        timer?.invalidate()
        timer = nil
    }

    private func updateState() {
        // Check if daemon is running
        daemonRunning = isDaemonRunning()

        if !daemonRunning {
            state = .stopped
            return
        }

        // Read state file
        guard let content = try? String(contentsOfFile: stateFilePath, encoding: .utf8) else {
            state = .stopped
            return
        }

        let trimmed = content.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        switch trimmed {
        case "idle":
            state = .idle
        case "recording":
            state = .recording
        case "transcribing":
            state = .transcribing
        default:
            state = .stopped
        }
    }

    private func isDaemonRunning() -> Bool {
        // First check if launchd service is running
        let launchctlTask = Process()
        launchctlTask.launchPath = "/bin/launchctl"
        launchctlTask.arguments = ["list", "io.voxtype.daemon"]
        launchctlTask.standardOutput = FileHandle.nullDevice
        launchctlTask.standardError = FileHandle.nullDevice

        do {
            try launchctlTask.run()
            launchctlTask.waitUntilExit()
            if launchctlTask.terminationStatus == 0 {
                return true
            }
        } catch {}

        // Prefer `voxtype.lock` (flock-backed) and fall back to legacy `pid`.
        // On macOS, `kill(pid, 0)` succeeds for `<defunct>` zombie processes,
        // so probe `flock(LOCK_SH | LOCK_NB)` first and reject `SZOMB` zombies.
        let lockPath = (VoxtypeStatusMonitor.runtimeDir as NSString).appendingPathComponent("voxtype.lock")
        let fd = open(lockPath, O_RDONLY)
        if fd >= 0 {
            defer { close(fd) }
            if flock(fd, LOCK_SH | LOCK_NB) != 0 && errno == EWOULDBLOCK {
                return true
            }
            _ = flock(fd, LOCK_UN)
        }

        for filename in ["voxtype.lock", "pid"] {
            let pidPath = (VoxtypeStatusMonitor.runtimeDir as NSString).appendingPathComponent(filename)
            guard let pidString = try? String(contentsOfFile: pidPath, encoding: .utf8),
                  let pid = Int32(pidString.trimmingCharacters(in: .whitespacesAndNewlines)),
                  pid > 1 else {
                continue
            }

            if kill(pid, 0) == 0 && !Self.isZombie(pid: pid) {
                return true
            }
        }

        return false
    }

    private static func isZombie(pid: Int32) -> Bool {
        var mib: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_PID, pid]
        var info = kinfo_proc()
        var size = MemoryLayout<kinfo_proc>.stride
        let result = sysctl(&mib, u_int(mib.count), &info, &size, nil, 0)
        return result == 0 && size > 0 && Int32(info.kp_proc.p_stat) == SZOMB
    }
}

enum VoxtypeState {
    case idle
    case recording
    case transcribing
    case stopped
}
