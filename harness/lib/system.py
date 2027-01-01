"""What Windows does in another way than macOS and Linux: a lock on a file, and the end of a process with all it
started."""
import ctypes
import os
import signal
import time

if os.name == "nt":
    import msvcrt
else:
    import fcntl

# constraint: a Windows lock is exclusive and keeps every other handle from the bytes it covers, so the locks lie past
# what a file holds: a shared holder takes the one byte its process id names, a holder alone takes every byte
FIRST_BYTE = 1 << 30
BYTES = 1 << 30


def locked(path, shared=False, wait=True):
    """The file at `path`, made where it is missing and open to append, held until it is closed: by one process alone,
    or by each that asks `shared`. Without `wait`, BlockingIOError when a holder keeps it out."""
    path.parent.mkdir(parents=True, exist_ok=True)
    handle = path.open("a+")
    if os.name != "nt":
        fcntl.flock(handle, (fcntl.LOCK_SH if shared else fcntl.LOCK_EX) | (0 if wait else fcntl.LOCK_NB))
        return handle
    os.lseek(handle.fileno(), FIRST_BYTE + (os.getpid() if shared else 0), os.SEEK_SET)
    while True:
        try:
            msvcrt.locking(handle.fileno(), msvcrt.LK_NBLCK, 1 if shared else BYTES)
            return handle
        except PermissionError:
            if not wait:
                raise BlockingIOError(f"{path} is locked") from None
            time.sleep(0.1)


def stop_call(process):
    """A call that stops a process begun in a session of its own and every process it started, those whose own parent
    has ended included: on macOS and Linux by SIGTERM to its process group."""
    if os.name != "nt":
        return lambda: os.killpg(process.pid, signal.SIGTERM)
    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel32.CreateJobObjectW.restype = ctypes.c_void_p
    kernel32.AssignProcessToJobObject.argtypes = ctypes.c_void_p, ctypes.c_void_p
    kernel32.TerminateJobObject.argtypes = ctypes.c_void_p, ctypes.c_uint
    kernel32.CloseHandle.argtypes = (ctypes.c_void_p,)
    job = kernel32.CreateJobObjectW(None, None)
    if not kernel32.AssignProcessToJobObject(job, int(process._handle)):
        raise ctypes.WinError(ctypes.get_last_error())

    def stop():
        kernel32.TerminateJobObject(job, 1)
        kernel32.CloseHandle(job)
    return stop
