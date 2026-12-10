"""Windows Job Objects for the bench: every harness (and everything it starts) runs in a job
that is killed when the task ends, so no process outlives its task.

The process is created suspended, put in the job, then resumed, so even its first child is
inside. On other systems a process group stands in (the bench is Windows-first).
"""

import ctypes
import os
import signal
import subprocess
import sys

IS_WINDOWS = sys.platform == "win32"

if IS_WINDOWS:
    from ctypes import wintypes

    _k32 = ctypes.WinDLL("kernel32", use_last_error=True)
    _ntdll = ctypes.WinDLL("ntdll")

    class _IoCounters(ctypes.Structure):
        _fields_ = [(n, ctypes.c_ulonglong) for n in (
            "ReadOperationCount", "WriteOperationCount", "OtherOperationCount",
            "ReadTransferCount", "WriteTransferCount", "OtherTransferCount")]

    class _BasicLimit(ctypes.Structure):
        _fields_ = [
            ("PerProcessUserTimeLimit", ctypes.c_int64), ("PerJobUserTimeLimit", ctypes.c_int64),
            ("LimitFlags", wintypes.DWORD), ("MinimumWorkingSetSize", ctypes.c_size_t),
            ("MaximumWorkingSetSize", ctypes.c_size_t), ("ActiveProcessLimit", wintypes.DWORD),
            ("Affinity", ctypes.c_size_t), ("PriorityClass", wintypes.DWORD),
            ("SchedulingClass", wintypes.DWORD)]

    class _ExtendedLimit(ctypes.Structure):
        _fields_ = [
            ("BasicLimitInformation", _BasicLimit), ("IoInfo", _IoCounters),
            ("ProcessMemoryLimit", ctypes.c_size_t), ("JobMemoryLimit", ctypes.c_size_t),
            ("PeakProcessMemoryUsed", ctypes.c_size_t), ("PeakJobMemoryUsed", ctypes.c_size_t)]

    _k32.CreateJobObjectW.restype = wintypes.HANDLE
    _k32.CreateJobObjectW.argtypes = [wintypes.LPVOID, wintypes.LPCWSTR]
    _k32.SetInformationJobObject.argtypes = [wintypes.HANDLE, ctypes.c_int, wintypes.LPVOID, wintypes.DWORD]
    _k32.AssignProcessToJobObject.argtypes = [wintypes.HANDLE, wintypes.HANDLE]
    _k32.TerminateJobObject.argtypes = [wintypes.HANDLE, wintypes.UINT]
    _k32.QueryInformationJobObject.argtypes = [wintypes.HANDLE, ctypes.c_int, wintypes.LPVOID, wintypes.DWORD, wintypes.LPDWORD]
    _k32.CloseHandle.argtypes = [wintypes.HANDLE]
    _ntdll.NtResumeProcess.argtypes = [wintypes.HANDLE]

    _KILL_ON_JOB_CLOSE = 0x2000
    _EXTENDED_LIMIT_INFORMATION = 9
    _BASIC_PROCESS_ID_LIST = 3
    _CREATE_SUSPENDED = 0x4
    _CREATE_NEW_PROCESS_GROUP = 0x200
    _CREATE_NO_WINDOW = 0x08000000


class Job:
    """Starts one process tree; `close()` kills whatever of it is still running."""

    def __init__(self, cmd, cwd, env, stdout, stderr, stdin=subprocess.DEVNULL):
        self.handle = None
        if IS_WINDOWS:
            self.handle = _k32.CreateJobObjectW(None, None)
            if not self.handle:
                raise OSError(ctypes.get_last_error(), "CreateJobObject")
            info = _ExtendedLimit()
            info.BasicLimitInformation.LimitFlags = _KILL_ON_JOB_CLOSE
            if not _k32.SetInformationJobObject(self.handle, _EXTENDED_LIMIT_INFORMATION,
                                                ctypes.byref(info), ctypes.sizeof(info)):
                raise OSError(ctypes.get_last_error(), "SetInformationJobObject")
            flags = _CREATE_SUSPENDED | _CREATE_NEW_PROCESS_GROUP | _CREATE_NO_WINDOW
            self.proc = subprocess.Popen(cmd, cwd=cwd, env=env, stdin=stdin, stdout=stdout,
                                         stderr=stderr, creationflags=flags)
            if not _k32.AssignProcessToJobObject(self.handle, int(self.proc._handle)):
                err = ctypes.get_last_error()
                self.proc.kill()
                raise OSError(err, "AssignProcessToJobObject")
            _ntdll.NtResumeProcess(int(self.proc._handle))
        else:
            self.proc = subprocess.Popen(cmd, cwd=cwd, env=env, stdin=stdin, stdout=stdout,
                                         stderr=stderr, start_new_session=True)

    def pids(self):
        """The ids of every process now in the job (Windows), else the leader's."""
        if not IS_WINDOWS:
            return [self.proc.pid] if self.proc.poll() is None else []
        n = 1024
        buf = (ctypes.c_uint64 * (n + 1))()
        if not _k32.QueryInformationJobObject(self.handle, _BASIC_PROCESS_ID_LIST, buf,
                                              ctypes.sizeof(buf), None):
            return []
        # JOBOBJECT_BASIC_PROCESS_ID_LIST: two DWORDs (assigned, listed), then the ids as
        # pointer-sized values.
        count = ctypes.cast(buf, ctypes.POINTER(wintypes.DWORD))[1]
        return [int(buf[1 + i]) for i in range(min(count, n))]

    def wait(self, timeout):
        try:
            return self.proc.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            return None

    def close(self):
        """Kills everything still in the job. Returns how many processes were left."""
        left = len(self.pids())
        if IS_WINDOWS:
            _k32.TerminateJobObject(self.handle, 1)
            _k32.CloseHandle(self.handle)
            self.handle = None
        else:
            try:
                os.killpg(self.proc.pid, signal.SIGKILL)
            except (ProcessLookupError, PermissionError):
                pass
        try:
            self.proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            pass
        return left
