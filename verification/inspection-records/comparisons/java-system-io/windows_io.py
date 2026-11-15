"""Read-only Win32 process-I/O and PDH queries for an owned diagnostic child."""
from __future__ import annotations

import ctypes
from ctypes import wintypes
import math
import os
import time

if os.name != "nt":
    raise RuntimeError("This diagnostic requires Windows")

MORE_DATA = 0x800007D2
FMT_DOUBLE = 0x00000200
kernel = ctypes.WinDLL("kernel32", use_last_error=True)
pdh = ctypes.WinDLL("pdh", use_last_error=True)
HANDLE = wintypes.HANDLE
DWORD_PTR = ctypes.c_size_t


class IOCounters(ctypes.Structure):
    _fields_ = [(name, ctypes.c_ulonglong) for name in (
        "ReadOperationCount", "WriteOperationCount", "OtherOperationCount",
        "ReadTransferCount", "WriteTransferCount", "OtherTransferCount")]


class CounterInfoPrefix(ctypes.Structure):
    _fields_ = [("dwLength", wintypes.DWORD), ("dwType", wintypes.DWORD),
                ("CVersion", wintypes.DWORD), ("CStatus", wintypes.DWORD),
                ("lScale", wintypes.LONG), ("lDefaultScale", wintypes.LONG),
                ("dwUserData", DWORD_PTR), ("dwQueryUserData", DWORD_PTR),
                ("szFullPath", wintypes.LPWSTR)]


class CounterNumber(ctypes.Union):
    _fields_ = [("longValue", wintypes.LONG), ("doubleValue", ctypes.c_double),
                ("largeValue", ctypes.c_longlong), ("stringValue", ctypes.c_void_p)]


class CounterValue(ctypes.Structure):
    _anonymous_ = ("number",)
    _fields_ = [("CStatus", wintypes.DWORD), ("number", CounterNumber)]


def bind(library, name, arguments, result=wintypes.LONG):
    function = getattr(library, name)
    function.argtypes = arguments
    function.restype = result
    return function


process_io = bind(kernel, "GetProcessIoCounters", [HANDLE, ctypes.POINTER(IOCounters)], wintypes.BOOL)
process_times = bind(kernel, "GetProcessTimes", [HANDLE, *([ctypes.POINTER(wintypes.FILETIME)] * 4)], wintypes.BOOL)
query_image = bind(kernel, "QueryFullProcessImageNameW", [HANDLE, wintypes.DWORD, wintypes.LPWSTR, ctypes.POINTER(wintypes.DWORD)], wintypes.BOOL)
open_query = bind(pdh, "PdhOpenQueryW", [wintypes.LPCWSTR, DWORD_PTR, ctypes.POINTER(HANDLE)])
add_english = bind(pdh, "PdhAddEnglishCounterW", [HANDLE, wintypes.LPCWSTR, DWORD_PTR, ctypes.POINTER(HANDLE)])
add_localized = bind(pdh, "PdhAddCounterW", [HANDLE, wintypes.LPCWSTR, DWORD_PTR, ctypes.POINTER(HANDLE)])
counter_info = bind(pdh, "PdhGetCounterInfoW", [HANDLE, wintypes.BOOLEAN, ctypes.POINTER(wintypes.DWORD), ctypes.c_void_p])
expand_path = bind(pdh, "PdhExpandWildCardPathW", [wintypes.LPCWSTR, wintypes.LPCWSTR, wintypes.LPWSTR, ctypes.POINTER(wintypes.DWORD), wintypes.DWORD])
remove_counter = bind(pdh, "PdhRemoveCounter", [HANDLE])
collect_query = bind(pdh, "PdhCollectQueryData", [HANDLE])
format_counter = bind(pdh, "PdhGetFormattedCounterValue", [HANDLE, wintypes.DWORD, ctypes.POINTER(wintypes.DWORD), ctypes.POINTER(CounterValue)])
close_query = bind(pdh, "PdhCloseQuery", [HANDLE])


def code(status):
    return int(status) & 0xFFFFFFFF


def checked(status, operation):
    if code(status):
        raise OSError(f"{operation} returned PDH 0x{code(status):08x}")


def process_identity(handle, expected_executable):
    created, ended, kernel_time, user_time = (wintypes.FILETIME() for _ in range(4))
    if not process_times(handle, ctypes.byref(created), ctypes.byref(ended), ctypes.byref(kernel_time), ctypes.byref(user_time)):
        raise ctypes.WinError(ctypes.get_last_error())
    length = wintypes.DWORD(32768)
    image = ctypes.create_unicode_buffer(length.value)
    if not query_image(handle, 0, image, ctypes.byref(length)):
        raise ctypes.WinError(ctypes.get_last_error())
    if os.path.normcase(os.path.abspath(image.value)) != os.path.normcase(os.path.abspath(expected_executable)):
        raise RuntimeError("Owned child executable identity differs")
    return {"executable": image.value, "creation_filetime": (created.dwHighDateTime << 32) | created.dwLowDateTime}


def io_sample(handle):
    counters = IOCounters()
    if not process_io(handle, ctypes.byref(counters)):
        raise ctypes.WinError(ctypes.get_last_error())
    return {name: getattr(counters, name) for name, _ in counters._fields_}


class DiskCounters:
    PATTERNS = (
        r"\PhysicalDisk(*)\Current Disk Queue Length",
        r"\PhysicalDisk(*)\Avg. Disk sec/Write",
        r"\PhysicalDisk(*)\Disk Writes/sec",
        r"\PhysicalDisk(*)\Disk Write Bytes/sec",
        r"\Processor(_Total)\% Processor Time",
    )

    def __init__(self):
        self.query = HANDLE()
        self.counters = []
        checked(open_query(None, 0, ctypes.byref(self.query)), "PdhOpenQueryW")
        try:
            for pattern in self.PATTERNS:
                wildcard = HANDLE()
                checked(add_english(self.query, pattern, 0, ctypes.byref(wildcard)), "PdhAddEnglishCounterW")
                try:
                    localized = self._localized_path(wildcard)
                    for path in self._expanded(localized):
                        handle = HANDLE()
                        checked(add_localized(self.query, path, 0, ctypes.byref(handle)), "PdhAddCounterW")
                        self.counters.append((pattern, path, handle))
                finally:
                    checked(remove_counter(wildcard), "PdhRemoveCounter")
        except Exception:
            self.close()
            raise

    @staticmethod
    def _localized_path(handle):
        size = wintypes.DWORD()
        status = code(counter_info(handle, False, ctypes.byref(size), None))
        if status != MORE_DATA or size.value < ctypes.sizeof(CounterInfoPrefix):
            raise OSError(f"Unexpected PDH counter metadata status 0x{status:08x}")
        buffer = ctypes.create_string_buffer(size.value)
        checked(counter_info(handle, False, ctypes.byref(size), buffer), "PdhGetCounterInfoW")
        return CounterInfoPrefix.from_buffer(buffer).szFullPath

    @staticmethod
    def _expanded(path):
        if "*" not in path:
            return [path]
        size = wintypes.DWORD()
        status = code(expand_path(None, path, None, ctypes.byref(size), 0))
        if status != MORE_DATA or not size.value:
            raise OSError(f"Unexpected PDH expansion status 0x{status:08x}")
        buffer = ctypes.create_unicode_buffer(size.value)
        checked(expand_path(None, path, buffer, ctypes.byref(size), 0), "PdhExpandWildCardPathW")
        return [part for part in buffer[:size.value].split("\0") if part]

    def describe(self):
        return [{"english_pattern": pattern, "localized_path": path} for pattern, path, _ in self.counters]

    def sample(self):
        status = code(collect_query(self.query))
        values = []
        for pattern, path, handle in self.counters:
            kind, value = wintypes.DWORD(), CounterValue()
            formatted = code(format_counter(handle, FMT_DOUBLE, ctypes.byref(kind), ctypes.byref(value)))
            valid = status == 0 and formatted == 0 and value.CStatus in (0, 1) and math.isfinite(value.doubleValue)
            values.append({"english_pattern": pattern, "localized_path": path,
                           "format_status": formatted, "data_status": value.CStatus,
                           "value": value.doubleValue if valid else None})
        return {"collect_status": status, "values": values}

    def close(self):
        if self.query:
            checked(close_query(self.query), "PdhCloseQuery")
            self.query = HANDLE()


def monitor_owned_process(process, executable, timeout, disk_query, io_interval=0.05, disk_interval=0.1):
    # Popen retains the exact Windows process handle until this function returns.
    handle = HANDLE(int(process._handle))
    identity = process_identity(handle, executable)
    samples = []
    began = time.perf_counter()
    next_disk = began
    last_disk = None
    try:
        while True:
            now = time.perf_counter()
            if now - began > timeout:
                process.kill()
                process.wait(timeout=10)
                raise TimeoutError("Owned diagnostic JVM exceeded its timeout")
            stamp = time.time_ns()
            if now >= next_disk:
                last_disk = disk_query.sample()
                last_disk["sample_unix_ns"] = stamp
                next_disk = now + disk_interval
            samples.append({"unix_ns": stamp, "elapsed_ms": (now - began) * 1000,
                            "io": io_sample(handle), "pdh": last_disk})
            if process.poll() is not None:
                break
            time.sleep(io_interval)
        return {"process_identity": identity, "pid": process.pid, "io_interval_ms": io_interval * 1000,
                "disk_interval_ms": disk_interval * 1000, "counter_paths": disk_query.describe(), "samples": samples}
    except BaseException:
        if process.poll() is None:
            process.kill()
            process.wait(timeout=10)
        raise
    finally:
        disk_query.close()
