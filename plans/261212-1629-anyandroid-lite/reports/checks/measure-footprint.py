#!/usr/bin/env python3
"""1 Hz macOS host footprint sampler for AnyAndroid Lite / Isolated benchmarks.

Measures real Apple Silicon `ri_phys_footprint` (via proc_pid_rusage RUSAGE_INFO_V4),
RSS, cumulative CPU-seconds, and host vm_stat compressed/swap counts across a set of PIDs
(e.g., avo-vmm + anyprofile-view) without relying on Activity Monitor snapshots or RSS alone.
"""

import argparse
import csv
import ctypes
import re
import statistics
import subprocess
import time

RUSAGE_INFO_V4 = 4
MAC_LIBC = ctypes.CDLL("libSystem.B.dylib")


class RusageInfoV4(ctypes.Structure):
    _fields_ = [
        ("ri_uuid", ctypes.c_uint8 * 16),
        ("ri_user_time", ctypes.c_uint64),
        ("ri_system_time", ctypes.c_uint64),
        ("ri_pkg_idle_wkups", ctypes.c_uint64),
        ("ri_interrupt_wkups", ctypes.c_uint64),
        ("ri_pageins", ctypes.c_uint64),
        ("ri_wired_size", ctypes.c_uint64),
        ("ri_resident_size", ctypes.c_uint64),
        ("ri_phys_footprint", ctypes.c_uint64),
        ("ri_proc_start_abstime", ctypes.c_uint64),
        ("ri_proc_exit_abstime", ctypes.c_uint64),
        ("ri_child_user_time", ctypes.c_uint64),
        ("ri_child_system_time", ctypes.c_uint64),
        ("ri_child_pkg_idle_wkups", ctypes.c_uint64),
        ("ri_child_interrupt_wkups", ctypes.c_uint64),
        ("ri_child_pageins", ctypes.c_uint64),
        ("ri_child_elapsed_abstime", ctypes.c_uint64),
        ("ri_diskio_bytesread", ctypes.c_uint64),
        ("ri_diskio_byteswritten", ctypes.c_uint64),
        ("ri_cpu_time_qos_default", ctypes.c_uint64),
        ("ri_cpu_time_qos_maintenance", ctypes.c_uint64),
        ("ri_cpu_time_qos_background", ctypes.c_uint64),
        ("ri_cpu_time_qos_utility", ctypes.c_uint64),
        ("ri_cpu_time_qos_legacy", ctypes.c_uint64),
        ("ri_cpu_time_qos_user_initiated", ctypes.c_uint64),
        ("ri_cpu_time_qos_user_interactive", ctypes.c_uint64),
        ("ri_billed_system_time", ctypes.c_uint64),
        ("ri_serviced_system_time", ctypes.c_uint64),
        ("ri_logical_writes", ctypes.c_uint64),
        ("ri_lifetime_max_phys_footprint", ctypes.c_uint64),
        ("ri_instructions", ctypes.c_uint64),
        ("ri_cycles", ctypes.c_uint64),
        ("ri_billed_energy", ctypes.c_uint64),
        ("ri_serviced_energy", ctypes.c_uint64),
        ("ri_interval_max_phys_footprint", ctypes.c_uint64),
        ("ri_runnable_time", ctypes.c_uint64),
    ]


class MachTimebaseInfo(ctypes.Structure):
    _fields_ = [("numer", ctypes.c_uint32), ("denom", ctypes.c_uint32)]


def timebase_ns_per_tick() -> float:
    tb = MachTimebaseInfo()
    MAC_LIBC.mach_timebase_info(ctypes.byref(tb))
    return tb.numer / tb.denom if tb.denom else 1.0


def sample_pid(pid: int, ns_per_tick: float):
    info = RusageInfoV4()
    if MAC_LIBC.proc_pid_rusage(pid, RUSAGE_INFO_V4, ctypes.byref(info)) != 0:
        return None
    cpu_sec = (info.ri_user_time + info.ri_system_time) * ns_per_tick / 1e9
    return {
        "started": info.ri_proc_start_abstime,
        "phys_footprint_bytes": info.ri_phys_footprint,
        "rss_bytes": info.ri_resident_size,
        "cpu_seconds": cpu_sec,
        "pageins": info.ri_pageins,
    }


def host_vm_stats():
    out = subprocess.check_output(["vm_stat"], text=True)
    m_page = re.search(r"page size of (\d+) bytes", out)
    page_bytes = int(m_page.group(1)) if m_page else 16384

    def pages(label: str) -> int:
        m = re.search(rf"{re.escape(label)}:\s+(\d+)\.", out)
        return int(m.group(1)) if m else 0

    compressed_mib = pages("Pages occupied by compressor") * page_bytes / (1024 * 1024)
    swapouts = pages("Swapouts")
    return round(compressed_mib, 2), swapouts


def discover_avo_pids():
    out = subprocess.run(["pgrep", "-x", "avo-vmm|anyprofile-vmm|anyprofile-view"], capture_output=True, text=True)
    return [int(line) for line in out.stdout.splitlines() if line.strip().isdigit()]


def main():
    p = argparse.ArgumentParser(description="Sample macOS ri_phys_footprint and CPU-seconds at 1 Hz.")
    p.add_argument("--pids", help="Comma-separated PIDs (default: auto-discover avo-vmm and anyprofile-view)")
    p.add_argument("--duration", type=int, default=120, help="Sampling duration in seconds (default: 120)")
    p.add_argument("--warmup", type=int, default=0, help="Warmup wait before sampling in seconds (default: 0)")
    p.add_argument("--out", help="Optional CSV output path")
    p.add_argument("--expected-procs", type=int, help="Required process count including helpers")
    p.add_argument("--app-baseline-mib", type=float, default=0, help="Clean app footprint to subtract when its PID is included")
    args = p.parse_args()
    if args.duration < 1 or args.warmup < 0 or not 0 <= args.app_baseline_mib < float('inf'):
        p.error("invalid duration, warmup or baseline")
    if args.app_baseline_mib and not args.pids:
        p.error("include the main app explicitly via --pids when subtracting its baseline")
    explicit = None
    if args.pids is not None:
        if not re.fullmatch(r"[1-9][0-9]*(,[1-9][0-9]*)*", args.pids):
            p.error("expected comma-separated positive PIDs")
        explicit = [int(x) for x in args.pids.split(',')]
        if len(set(explicit)) != len(explicit) or max(explicit) > 2147483647:
            p.error("duplicate or out-of-range PID")

    if args.warmup > 0:
        time.sleep(args.warmup)

    ns_per_tick = timebase_ns_per_tick()
    rows = []
    started = {}
    start = time.monotonic()
    for sec in range(args.duration):
        pids = explicit or discover_avo_pids()
        if not pids or (args.expected_procs is not None and len(pids) != args.expected_procs):
            p.error(f"invalid sample at {sec}s: unexpected process count {len(pids)}")
        if sec and set(pids) != started.keys():
            p.error(f"invalid sample at {sec}s: process set changed")
        fp_bytes = 0
        rss_bytes = 0
        cpu_sec = 0.0
        for pid in pids:
            s = sample_pid(pid, ns_per_tick)
            if s is None or started.setdefault(pid, s["started"]) != s["started"]:
                p.error(f"invalid sample at {sec}s: PID {pid} unavailable or reused")
            fp_bytes += s["phys_footprint_bytes"]
            rss_bytes += s["rss_bytes"]
            cpu_sec += s["cpu_seconds"]
        footprint = fp_bytes / (1024 * 1024) - args.app_baseline_mib
        if footprint <= 0:
            p.error(f"invalid sample at {sec}s: non-positive footprint")
        comp_mib, swapouts = host_vm_stats()
        rows.append({
            "t_sec": sec,
            "alive_procs": len(pids),
            "phys_footprint_mib": round(footprint, 2),
            "rss_mib": round(rss_bytes / (1024 * 1024), 2),
            "cpu_seconds_total": round(cpu_sec, 4),
            "host_compressed_mib": comp_mib,
            "host_swapouts": swapouts,
        })
        if sec + 1 < args.duration:
            target = start + sec + 1
            sleep_for = target - time.monotonic()
            if sleep_for > 0:
                time.sleep(sleep_for)

    if args.out:
        with open(args.out, "w", newline="") as f:
            w = csv.DictWriter(f, fieldnames=list(rows[0].keys()))
            w.writeheader()
            w.writerows(rows)

    fps = [r["phys_footprint_mib"] for r in rows]
    med = statistics.median(fps)
    q1, q3 = (statistics.quantiles(fps, n=4)[0], statistics.quantiles(fps, n=4)[2]) if len(fps) >= 4 else (min(fps), max(fps))
    cpu_delta = round(rows[-1]["cpu_seconds_total"] - rows[0]["cpu_seconds_total"], 3) if len(rows) >= 2 else 0.0
    swap_delta = rows[-1]["host_swapouts"] - rows[0]["host_swapouts"] if len(rows) >= 2 else 0
    print(
        f"samples={len(rows)} procs={rows[-1]['alive_procs']} "
        f"phys_footprint_mib: median={med:.2f} min={min(fps):.2f} max={max(fps):.2f} iqr={q3-q1:.2f} "
        f"cpu_delta_s={cpu_delta} swapouts_delta={swap_delta}"
    )


if __name__ == "__main__":
    main()
