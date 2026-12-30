import Darwin
import Foundation

/// Mochis: who may use the socket. With Mochis as the parent, that is Mochis itself, and the programs it allows
/// (its tool server) only when Mochis started them, through the engine, so a copy of the same program started by
/// anybody else isn't let in. Nothing set, as when somebody runs the helper by hand, means anybody who can open
/// the socket.
enum PeerGate {
    private static var allowed: Set<String> = []
    private static var root: pid_t = 0
    private static let lock = NSLock()

    static func allow(pid: pid_t) {
        lock.lock(); root = pid; lock.unlock()
        if let path = executable(of: pid) { allow(path: path) }
    }

    static func allow(path: String) {
        lock.lock(); defer { lock.unlock() }
        allowed.insert(canonical(path))
    }

    static func admits(fd: Int32) -> Bool {
        lock.lock(); let (paths, root) = (allowed, self.root); lock.unlock()
        if paths.isEmpty { return true }
        var pid: pid_t = 0
        var size = socklen_t(MemoryLayout<pid_t>.size)
        guard getsockopt(fd, SOL_LOCAL, LOCAL_PEERPID, &pid, &size) == 0, pid > 0,
              let path = executable(of: pid), paths.contains(canonical(path)) else { return false }
        return root == 0 || descends(pid, from: root)
    }

    /// Whether `root` is the process or one of its ancestors.
    private static func descends(_ pid: pid_t, from root: pid_t) -> Bool {
        var current = pid
        for _ in 0..<32 {
            if current == root { return true }
            if current <= 1 { return false }
            var info = proc_bsdinfo()
            let size = Int32(MemoryLayout<proc_bsdinfo>.size)
            guard proc_pidinfo(current, PROC_PIDTBSDINFO, 0, &info, size) == size else { return false }
            current = pid_t(info.pbi_ppid)
        }
        return false
    }

    private static func canonical(_ path: String) -> String {
        URL(fileURLWithPath: path).resolvingSymlinksInPath().standardizedFileURL.path
    }

    private static func executable(of pid: pid_t) -> String? {
        var buffer = [CChar](repeating: 0, count: 4 * Int(MAXPATHLEN))
        let length = proc_pidpath(pid, &buffer, UInt32(buffer.count))
        return length > 0 ? String(cString: buffer) : nil
    }
}
