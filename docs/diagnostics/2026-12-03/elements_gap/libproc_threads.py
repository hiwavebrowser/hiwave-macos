"""Per-thread name and CPU time of a process from libproc (proc_pidinfo PROC_PIDLISTTHREADIDS and
PROC_PIDTHREADID64INFO): the kernel's own accounting, as `ps -M` reads it, plus the thread's name. No
debugger or sampler is attached."""
import ctypes, ctypes.util

lib = ctypes.CDLL(ctypes.util.find_library('proc') or '/usr/lib/libproc.dylib')
PROC_PIDLISTTHREADIDS = 28
PROC_PIDTHREADID64INFO = 15


class ThreadInfo(ctypes.Structure):
    _fields_ = [('pth_user_time', ctypes.c_uint64), ('pth_system_time', ctypes.c_uint64),
                ('pth_cpu_usage', ctypes.c_int32), ('pth_policy', ctypes.c_int32),
                ('pth_run_state', ctypes.c_int32), ('pth_flags', ctypes.c_int32),
                ('pth_sleep_time', ctypes.c_int32), ('pth_curpri', ctypes.c_int32),
                ('pth_priority', ctypes.c_int32), ('pth_maxpriority', ctypes.c_int32),
                ('pth_name', ctypes.c_char * 64)]


def threads(pid):
    """[(thread id, name, cpu ns)] or None when the process is gone or refuses."""
    buf = (ctypes.c_uint64 * 4096)()
    n = lib.proc_pidinfo(pid, PROC_PIDLISTTHREADIDS, 0, buf, ctypes.sizeof(buf))
    if n <= 0:
        return None
    out = []
    for i in range(n // 8):
        info = ThreadInfo()
        if lib.proc_pidinfo(pid, PROC_PIDTHREADID64INFO, ctypes.c_uint64(buf[i]), ctypes.byref(info), ctypes.sizeof(info)) <= 0:
            continue
        out.append((int(buf[i]), info.pth_name.decode('utf-8', 'replace'), info.pth_user_time + info.pth_system_time))
    return out


if __name__ == '__main__':
    import os, sys
    for t in threads(int(sys.argv[1]) if len(sys.argv) > 1 else os.getpid()):
        print(t)
