"""What a program costs on macOS, Linux and Windows: its wall and CPU seconds, its peak memory and, on macOS, the
instructions it retires; and the load of the machine.

Memory is in MB of 10^6 bytes. Each system gives its own figure as the peak, and PEAK names it, so that a figure of one
system is never read as one of another: `footprint_mb` on macOS, the peak memory footprint; `peak_private_mb` on
Windows, the peak of the private bytes; `peak_rss_mb` on Linux, the peak resident set, which is never below that of the
harness itself as it starts the program.
"""
import ctypes
import os
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path

PEAK = {"darwin": "footprint_mb", "win32": "peak_private_mb"}.get(sys.platform, "peak_rss_mb")


class MemoryCounters(ctypes.Structure):
    """PROCESS_MEMORY_COUNTERS of the Windows SDK's psapi.h."""
    _fields_ = [("cb", ctypes.c_uint32), ("PageFaultCount", ctypes.c_uint32)] + [
        (name, ctypes.c_size_t) for name in (
            "PeakWorkingSetSize", "WorkingSetSize", "QuotaPeakPagedPoolUsage", "QuotaPagedPoolUsage",
            "QuotaPeakNonPagedPoolUsage", "QuotaNonPagedPoolUsage", "PagefileUsage", "PeakPagefileUsage")]


class Measured(subprocess.Popen):
    """A process that tells what it cost, once wait() or communicate() has returned. On macOS it is /usr/bin/time -l,
    which alone gives the instructions and the peak footprint, and the program is its child."""

    def __init__(self, command, **options):
        if sys.platform == "darwin":
            self.report = tempfile.NamedTemporaryFile()
            command = ["/usr/bin/time", "-l", "-o", self.report.name, *command]
        super().__init__(command, **options)

    # constraint: Popen reaps a process here on macOS and Linux, and a reaped process leaves no usage to ask for
    def _try_wait(self, wait_flags):
        pid, status, self.usage = os.wait4(self.pid, wait_flags)
        return pid, status

    def program_pid(self):
        if sys.platform != "darwin":
            return self.pid
        for _ in range(100):
            found = subprocess.run(["pgrep", "-P", str(self.pid)], capture_output=True, text=True).stdout.split()
            if found:
                return int(found[0])
            time.sleep(0.05)
        raise RuntimeError(f"no child process under {self.pid}")

    def cost(self):
        """The CPU seconds, the instructions where the system gives them, and the peak memory; on macOS nan for a figure
        that `time` leaves out."""
        if sys.platform == "win32":
            created, exited, kernel, user = (ctypes.c_uint64() for _ in range(4))
            self._query("GetProcessTimes", *map(ctypes.byref, (created, exited, kernel, user)))
            return {"cpu_secs": (kernel.value + user.value) / 1e7, PEAK: self._memory().PeakPagefileUsage / 1e6}
        cpu = {"cpu_secs": self.usage.ru_utime + self.usage.ru_stime}
        if sys.platform == "darwin":
            return {**cpu, "instructions": self._reported("instructions retired"),
                    PEAK: self._reported("peak memory footprint") / 1e6}
        return {**cpu, PEAK: self.maxrss_mb()}

    def maxrss_mb(self):
        """The peak resident set of the program, which has ended."""
        if sys.platform == "win32":
            return self._memory().PeakWorkingSetSize / 1e6
        if sys.platform == "darwin":
            return self._reported("maximum resident set size") / 1e6
        return self.usage.ru_maxrss * 1024 / 1e6

    def rss_mb(self):
        """The resident set of the program, which still runs."""
        if sys.platform == "win32":
            return self._memory().WorkingSetSize / 1e6
        shown = subprocess.run(["ps", "-o", "rss=", "-p", str(self.program_pid())], capture_output=True, text=True)
        return int(shown.stdout) * 1024 / 1e6

    def _reported(self, label):
        found = re.search(rf"(\d+)\s+{label}", Path(self.report.name).read_text())
        return int(found.group(1)) if found else float("nan")

    def _memory(self):
        counters = MemoryCounters(cb=ctypes.sizeof(MemoryCounters))
        self._query("K32GetProcessMemoryInfo", ctypes.byref(counters), counters.cb)
        return counters

    def _query(self, function, *args):
        kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
        if not kernel32[function](ctypes.c_void_p(int(self._handle)), *args):
            raise ctypes.WinError(ctypes.get_last_error())


def run(command, stdout=subprocess.PIPE, env=None):
    """Run a program to its end: its exit code, its stdout, its stderr and what it cost, the wall seconds first."""
    started = time.monotonic()
    with Measured(command, stdout=stdout, stderr=subprocess.PIPE, errors="replace", env=env) as process:
        out, err = process.communicate()
        secs = time.monotonic() - started
        return process.returncode, out, err, {"secs": secs, **process.cost()}


def shown(cost):
    """What run() measured, as one run's line prints it."""
    instructions = f"instructions={cost['instructions'] / 1e9:.3f}G " if "instructions" in cost else ""
    return (f"secs={cost['secs']:.2f} cpu_secs={cost['cpu_secs']:.2f} {instructions}"
            f"{PEAK.removesuffix('_mb')}={cost[PEAK]:.0f}MB")


def uptime():
    """The line `uptime` prints, or that the system gives no load."""
    if sys.platform == "win32":
        return "Windows gives no load average"
    return subprocess.run(["uptime"], capture_output=True, text=True).stdout.strip()


def load_averages():
    """The 1, 5 and 15-minute load averages, or `none` where the system gives none."""
    return "/".join(f"{average:.2f}" for average in os.getloadavg()) if hasattr(os, "getloadavg") else "none"
