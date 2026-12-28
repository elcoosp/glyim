#!/usr/bin/env python3
"""Honest glyim-vs-rustc competitor benchmark harness.

Every case is a pair of programs (glyim `.g` and rustc `.rs`) that perform the
same computation. Both compilers are driven with the same optimization level
(`-O2` for glyim, `-C opt-level=2` for rustc), both target the host's native
triple through LLVM, and both link a standalone executable.

Measured per case and per compiler:

  * compile wall time, best of N, with two explicitly labelled cache states:
      - cold: the compiler's artifact cache directory is emptied before every
        compile (glyim has a whole-crate object cache; rustc has none, so the
        only coldness on rustc's side is the source file being touched);
      - warm: the same compile repeated immediately against the warm cache
        (glyim serves the cached object and only relinks; rustc recompiles
        with the OS page cache warm).
  * runtime of the produced binary, best of N;
  * on-disk size of the produced binary;
  * peak resident set size of the compiler process, read from
    `/usr/bin/time -l` (macOS) or `/usr/bin/time -v` (Linux).

The script writes a JSON document and a Markdown report (see `--json` and
`--markdown`). `results.md` in this directory is the report from the committed
run; re-run with `just competitor-bench` to regenerate.

This is a comparison, not a sales pitch: the report has a "where we lose"
section, and programs that glyim cannot currently compile at a useful size are
called out explicitly rather than dropped.
"""

from __future__ import annotations

import argparse
import json
import os
import platform
import resource
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
CASES_DIR = HERE / "cases"

GLYIM = os.environ.get("GLYIM_BIN", str(ROOT / "target" / "release" / "glyim-cli"))
RUSTC = os.environ.get("RUSTC", "rustc")

# Fixed, honest case list. Each case has <name>.g and <name>.rs in cases/.
CASES = [
    "hello",
    "loop_sum",
    "fib",
    "sieve",
    "mandelbrot",
    "trait_dispatch",
    "generic",
    "string_build",
]


def run_command(cmd, env=None, quiet_runtime=False):
    """Run cmd and return (CompletedProcess, wall_s, cpu_s).

    cpu_s is this child's user+sys time from RUSAGE_CHILDREN, which is
    resilient to other agents loading the shared machine.
    """
    before = resource.getrusage(resource.RUSAGE_CHILDREN)
    t0 = time.perf_counter()
    if quiet_runtime:
        proc = subprocess.run(cmd, stdout=subprocess.DEVNULL,
                              stderr=subprocess.DEVNULL, text=True, env=env)
    else:
        proc = subprocess.run(cmd, capture_output=True, text=True, env=env)
    elapsed = time.perf_counter() - t0
    after = resource.getrusage(resource.RUSAGE_CHILDREN)
    cpu = (after.ru_utime - before.ru_utime) + (after.ru_stime - before.ru_stime)
    return proc, elapsed, cpu


def capture(cmd):
    try:
        proc = subprocess.run(cmd, capture_output=True, text=True)
        return proc.stdout.strip() if proc.returncode == 0 else None
    except OSError:
        return None


def hardware_info():
    llvm_prefix = os.environ.get("LLVM_SYS_231_PREFIX")
    if llvm_prefix:
        llvm_config = f"{llvm_prefix}/bin/llvm-config"
    elif Path("/opt/homebrew/opt/llvm@23/bin/llvm-config").exists():
        llvm_config = "/opt/homebrew/opt/llvm@23/bin/llvm-config"
    else:
        llvm_config = "llvm-config-23"
    return {
        "uname": capture(["uname", "-a"]),
        "cpu": capture(["sysctl", "-n", "machdep.cpu.brand_string"]),
        "os": capture(["sw_vers", "-productVersion"])
        or capture(["uname", "-sr"]),
        "memory_bytes": capture(["sysctl", "-n", "hw.memsize"]),
        "rustc": capture([RUSTC, "-V"]),
        "glyim": capture([GLYIM, "--version"]),
        "llvm": capture([llvm_config, "--version"]),
        "python": platform.python_version(),
        "load_average_start": list(os.getloadavg()),
    }


def is_macos():
    return sys.platform == "darwin"


def compile_command(compiler, src, out):
    if compiler == "glyim":
        return [GLYIM, str(src), "--emit", "exec", "-O2", "-o", str(out)]
    return [RUSTC, str(src), "-C", "opt-level=2", "-o", str(out)]


def compile_env(compiler, cache_dir):
    env = os.environ.copy()
    if compiler == "glyim":
        env["GLYIM_CACHE_DIR"] = str(cache_dir)
    return env


def peak_rss_kb(compiler, src, out, cache_dir):
    """Run one cold compile under /usr/bin/time and parse peak RSS (KiB)."""
    if compiler == "glyim":
        shutil.rmtree(cache_dir, ignore_errors=True)
    cmd = compile_command(compiler, src, out)
    env = compile_env(compiler, cache_dir)
    if is_macos():
        wrapped = ["/usr/bin/time", "-l"] + cmd
        proc = subprocess.run(wrapped, capture_output=True, text=True, env=env)
        text = proc.stderr
        for line in text.splitlines():
            if "maximum resident set size" in line:
                # macOS prints "<bytes>  maximum resident set size".
                return int(line.split()[0]) // 1024
    else:
        wrapped = ["/usr/bin/time", "-v"] + cmd
        proc = subprocess.run(wrapped, capture_output=True, text=True, env=env)
        for line in proc.stderr.splitlines():
            if "Maximum resident set size" in line:
                return int(line.split(":")[1].strip())
    return None


def measure_case(name, cold_runs, warm_runs, runtime_runs, workdir):
    case = {"name": name, "compilers": {}}
    expected_exit = {}

    for compiler, ext in (("glyim", ".g"), ("rustc", ".rs")):
        src = CASES_DIR / f"{name}{ext}"
        if not src.exists():
            raise SystemExit(f"missing case source: {src}")
        out = workdir / f"{name}-{compiler}"
        cache_dir = workdir / f"cache-{name}-{compiler}"
        env = compile_env(compiler, cache_dir)

        cold_times = []
        cold_cpu = []
        warm_times = []
        warm_cpu = []
        for _ in range(cold_runs):
            shutil.rmtree(cache_dir, ignore_errors=True)
            os.utime(src, None)
            out.unlink(missing_ok=True)
            proc, elapsed, cpu = run_command(compile_command(compiler, src, out), env)
            if proc.returncode != 0:
                raise SystemExit(
                    f"{compiler} failed to compile {src.name}:\n"
                    f"{proc.stderr}\n{proc.stdout}"
                )
            cold_times.append(elapsed)
            cold_cpu.append(cpu)

        rss_kb = peak_rss_kb(compiler, src, out, cache_dir)

        for _ in range(warm_runs):
            os.utime(src, None)
            out.unlink(missing_ok=True)
            proc, elapsed, cpu = run_command(compile_command(compiler, src, out), env)
            if proc.returncode != 0:
                raise SystemExit(
                    f"{compiler} failed to compile {src.name}:\n"
                    f"{proc.stderr}\n{proc.stdout}"
                )
            warm_times.append(elapsed)
            warm_cpu.append(cpu)

        binary_size = out.stat().st_size

        run_times = []
        run_cpu = []
        exit_code = None
        for _ in range(runtime_runs):
            proc, elapsed, cpu = run_command([str(out)], quiet_runtime=True)
            exit_code = proc.returncode
            run_times.append(elapsed)
            run_cpu.append(cpu)

        expected_exit[compiler] = exit_code
        case["compilers"][compiler] = {
            "source": str(src.relative_to(ROOT)),
            "compile_cold_best_s": min(cold_times),
            "compile_cold_all_s": cold_times,
            "compile_cold_cpu_best_s": min(cold_cpu),
            "compile_warm_best_s": min(warm_times),
            "compile_warm_all_s": warm_times,
            "compile_warm_cpu_best_s": min(warm_cpu),
            "runtime_best_s": min(run_times),
            "runtime_all_s": run_times,
            "runtime_cpu_best_s": min(run_cpu),
            "runtime_cpu_all_s": run_cpu,
            "binary_bytes": binary_size,
            "compiler_peak_rss_kb": rss_kb,
            "exit_code": exit_code,
        }

    if expected_exit["glyim"] != expected_exit["rustc"]:
        raise SystemExit(
            f"case {name}: exit codes differ: glyim={expected_exit['glyim']} "
            f"rustc={expected_exit['rustc']}"
        )
    case["exit_code"] = expected_exit["glyim"]
    return case


def fmt_ms(seconds):
    return f"{seconds * 1000:.1f}"


def fmt_bytes(n):
    return f"{n / 1024:.1f}"


def fmt_rss(kb):
    return f"{kb / 1024:.1f}" if kb is not None else "n/a"


def render_markdown(report):
    lines = []
    lines.append("# glyim vs rustc — competitor benchmark")
    lines.append("")
    lines.append(
        "Generated by `perf/competitor/bench.py`. Both compilers are driven with "
        "`-O2` / `-C opt-level=2`, native target, and link a standalone binary. "
        "Every row is a matched pair of programs in `perf/competitor/cases/`."
    )
    lines.append("")
    lines.append("## Reproduce")
    lines.append("")
    lines.append("```bash")
    lines.append("export LLVM_SYS_231_PREFIX=/opt/homebrew/opt/llvm@23")
    lines.append("cargo build --release -p glyim-cli -p glyim-runtime")
    lines.append("just competitor-bench")
    lines.append("# or directly:")
    lines.append(
        "python3 perf/competitor/bench.py --json perf/competitor/results.json "
        "--markdown perf/competitor/results.md"
    )
    lines.append("```")
    lines.append("")
    lines.append(
        "Compile commands per case: "
        "`glyim <case>.g --emit exec -O2 -o <out>` and "
        "`rustc <case>.rs -C opt-level=2 -o <out>`."
    )
    lines.append("")
    lines.append("### Measurement method")
    lines.append("")
    lines.append(
        f"- Compile wall time: best of {report['settings']['cold_runs']} cold runs "
        f"and best of {report['settings']['warm_runs']} warm runs. Cold means the "
        "compiler's artifact cache directory is deleted before each compile "
        "(glyim: `GLYIM_CACHE_DIR`; rustc has no artifact cache) and the source "
        "is touched. Warm means the same compile is repeated immediately against "
        "the warm cache (glyim serves its cached object and relinks; rustc "
        "recompiles with the OS page cache warm)."
    )
    lines.append(
        f"- Runtime: best of {report['settings']['runtime_runs']} executions of "
        "the linked binary, including process startup."
    )
    lines.append(
        "- Binary size: on-disk size of the linked executable.\n"
        "- Compiler peak RSS: `maximum resident set size` from `/usr/bin/time -l` "
        "(macOS) on a cold compile."
    )
    lines.append(
        "- Parenthesized values are child user+sys CPU time (from "
        "`getrusage(RUSAGE_CHILDREN)`). On this shared machine the wall clock "
        "is inflated by other agents' load; the CPU column is the stable "
        "comparison."
    )
    lines.append("")
    lines.append("## Hardware and toolchain")
    lines.append("")
    hw = report["hardware"]
    lines.append(f"- Machine: {hw['uname']}")
    lines.append(f"- CPU: {hw['cpu']}")
    lines.append(f"- OS version: {hw['os']}")
    lines.append(f"- Memory: {int(hw['memory_bytes']) // (1024 ** 3)} GiB" if hw["memory_bytes"] else "- Memory: n/a")
    lines.append(f"- rustc: {hw['rustc']}")
    lines.append(f"- glyim: {hw['glyim']}")
    lines.append(f"- LLVM: {hw['llvm']}")
    lines.append(
        "- Load average at start: "
        + ", ".join(f"{x:.2f}" for x in hw["load_average_start"])
    )
    lines.append(
        "- Load average at end: "
        + ", ".join(f"{x:.2f}" for x in hw["load_average_end"])
    )
    lines.append("")
    lines.append(
        "The machine is shared with other agents; wall-clock numbers carry that "
        "noise. Treat best-of-N as a lower bound on each compiler's cost."
    )
    lines.append("")
    lines.append("## Results")
    lines.append("")
    lines.append(
        "| Case | Compiler | Compile cold ms (cpu) | Compile warm ms (cpu) | "
        "Runtime ms (cpu) | Binary KiB | Compiler peak RSS MiB |"
    )
    lines.append("|---|---|---:|---:|---:|---:|---:|")
    wins = {"glyim": 0, "rustc": 0}
    for case in report["cases"]:
        g = case["compilers"]["glyim"]
        r = case["compilers"]["rustc"]
        if g["runtime_cpu_best_s"] < r["runtime_cpu_best_s"]:
            wins["glyim"] += 1
        elif r["runtime_cpu_best_s"] < g["runtime_cpu_best_s"]:
            wins["rustc"] += 1
        lines.append(
            f"| {case['name']} | glyim | {fmt_ms(g['compile_cold_best_s'])} "
            f"({fmt_ms(g['compile_cold_cpu_best_s'])}) | "
            f"{fmt_ms(g['compile_warm_best_s'])} ({fmt_ms(g['compile_warm_cpu_best_s'])}) | "
            f"{fmt_ms(g['runtime_best_s'])} ({fmt_ms(g['runtime_cpu_best_s'])}) | "
            f"{fmt_bytes(g['binary_bytes'])} | {fmt_rss(g['compiler_peak_rss_kb'])} |"
        )
        lines.append(
            f"| {case['name']} | rustc | {fmt_ms(r['compile_cold_best_s'])} "
            f"({fmt_ms(r['compile_cold_cpu_best_s'])}) | "
            f"{fmt_ms(r['compile_warm_best_s'])} ({fmt_ms(r['compile_warm_cpu_best_s'])}) | "
            f"{fmt_ms(r['runtime_best_s'])} ({fmt_ms(r['runtime_cpu_best_s'])}) | "
            f"{fmt_bytes(r['binary_bytes'])} | {fmt_rss(r['compiler_peak_rss_kb'])} |"
        )
    lines.append("")
    lines.append("### Ratios (glyim / rustc; < 1 means glyim is faster/smaller)")
    lines.append("")
    lines.append(
        "| Case | Compile cold | Compile warm | Runtime wall | Runtime CPU | Binary size |"
    )
    lines.append("|---|---:|---:|---:|---:|---:|")
    for case in report["cases"]:
        g = case["compilers"]["glyim"]
        r = case["compilers"]["rustc"]

        def ratio(a, b):
            return f"{a / b:.2f}x" if b else "n/a"

        lines.append(
            f"| {case['name']} | {ratio(g['compile_cold_best_s'], r['compile_cold_best_s'])} | "
            f"{ratio(g['compile_warm_best_s'], r['compile_warm_best_s'])} | "
            f"{ratio(g['runtime_best_s'], r['runtime_best_s'])} | "
            f"{ratio(g['runtime_cpu_best_s'], r['runtime_cpu_best_s'])} | "
            f"{ratio(g['binary_bytes'], r['binary_bytes'])} |"
        )
    lines.append("")
    ties = len(report["cases"]) - wins["glyim"] - wins["rustc"]
    lines.append(
        f"Runtime wins by CPU time on this run: glyim {wins['glyim']} / "
        f"{len(report['cases'])}, rustc {wins['rustc']} / {len(report['cases'])}, "
        f"ties {ties}."
    )
    lines.append("")
    lines.append("## Where we lose")
    lines.append("")
    for item in report["where_we_lose"]:
        lines.append(f"- {item}")
    lines.append("")
    lines.append("## Where we win")
    lines.append("")
    for item in report["where_we_win"]:
        lines.append(f"- {item}")
    lines.append("")
    lines.append("## Cases observed but not benchmarked")
    lines.append("")
    for item in report["not_benchmarked"]:
        lines.append(f"- {item}")
    lines.append("")
    lines.append("## Notes")
    lines.append("")
    lines.append(
        "- `hello` uses the runtime FFI hook `glyim_stdout_write` on the glyim "
        "side and `println!` on the rustc side. Using `glyim --with-stdlib` with "
        "`println` is much slower to compile (measured ~86 s on this machine for "
        "the same hello program) because the whole stdlib is re-typechecked on "
        "every invocation."
    )
    lines.append(
        "- `string_build` uses a fixed 4096-byte `[u8; N]` buffer on both sides. "
        "`String::push_str` compiles on glyim but the resulting LLVM binary "
        "crashes at runtime on this machine; see the section above."
    )
    lines.append(
        "- `sieve` uses n=5000 on both sides. At n=10000 (and 20000) the glyim "
        "compile did not finish within 60 s (120 s for n=20000), while rustc "
        "compiled it in well under a second; a 5000-element sieve is the largest "
        "size measured here."
    )
    lines.append("")
    return "\n".join(lines) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cases", nargs="*", default=CASES)
    parser.add_argument("--cold-runs", type=int, default=3)
    parser.add_argument("--warm-runs", type=int, default=3)
    parser.add_argument("--runtime-runs", type=int, default=9)
    parser.add_argument("--json", type=Path)
    parser.add_argument("--markdown", type=Path)
    args = parser.parse_args()

    # Never let the harness itself inherit an artifact cache from a prior run.
    hardware = hardware_info()

    results = []
    with tempfile.TemporaryDirectory(prefix="glyim-competitor-") as tmp:
        workdir = Path(tmp)
        for name in args.cases:
            print(f"== {name}", file=sys.stderr)
            results.append(
                measure_case(name, args.cold_runs, args.warm_runs, args.runtime_runs, workdir)
            )

    hardware["load_average_end"] = list(os.getloadavg())

    report = {
        "hardware": hardware,
        "settings": {
            "cold_runs": args.cold_runs,
            "warm_runs": args.warm_runs,
            "runtime_runs": args.runtime_runs,
            "glyim_bin": GLYIM,
            "rustc_bin": RUSTC,
        },
        "cases": results,
        "where_we_lose": [],
        "not_benchmarked": [],
    }

    # Derive the honest "where we lose" / "where we win" bullets from the
    # CPU-time measurements (wall clock on this shared machine is dominated by
    # other agents' load).
    report["where_we_win"] = []
    for case in results:
        g = case["compilers"]["glyim"]
        r = case["compilers"]["rustc"]

        def compare(label, gl, rl, wall_g, wall_r):
            ratio = gl / rl if rl else float("inf")
            wall = f" ({fmt_ms(wall_g)} ms wall / {fmt_ms(wall_r)} ms wall)"
            if ratio > 1.05:
                report["where_we_lose"].append(
                    f"{label}, `{case['name']}`: glyim {fmt_ms(gl)} ms CPU vs rustc "
                    f"{fmt_ms(rl)} ms CPU ({ratio:.2f}x slower){wall}."
                )
            elif ratio < 0.95:
                report["where_we_win"].append(
                    f"{label}, `{case['name']}`: glyim {fmt_ms(gl)} ms CPU vs rustc "
                    f"{fmt_ms(rl)} ms CPU ({ratio:.2f}x faster){wall}."
                )

        compare(
            "Runtime",
            g["runtime_cpu_best_s"], r["runtime_cpu_best_s"],
            g["runtime_best_s"], r["runtime_best_s"],
        )
        compare(
            "Cold compile",
            g["compile_cold_cpu_best_s"], r["compile_cold_cpu_best_s"],
            g["compile_cold_best_s"], r["compile_cold_best_s"],
        )
        compare(
            "Warm compile",
            g["compile_warm_cpu_best_s"], r["compile_warm_cpu_best_s"],
            g["compile_warm_best_s"], r["compile_warm_best_s"],
        )

        size_ratio = g["binary_bytes"] / r["binary_bytes"]
        if size_ratio > 1.05:
            report["where_we_lose"].append(
                f"Binary size, `{case['name']}`: glyim {fmt_bytes(g['binary_bytes'])} KiB vs "
                f"rustc {fmt_bytes(r['binary_bytes'])} KiB ({size_ratio:.2f}x larger)."
            )
        elif size_ratio < 0.95:
            report["where_we_win"].append(
                f"Binary size, `{case['name']}`: glyim {fmt_bytes(g['binary_bytes'])} KiB vs "
                f"rustc {fmt_bytes(r['binary_bytes'])} KiB ({size_ratio:.2f}x smaller)."
            )

    report["not_benchmarked"] = [
        "`String::push_str` (LLVM executable): a program looping `let mut s = "
        "String::new(); s.push_str(\"abcdefghij\");` 100 times compiles but "
        "crashes with SIGSEGV/SIGBUS at runtime on glyim 0.10.0 "
        "(`glyim str.g --emit exec -O2 -o s && ./s`).",
        "Generic function with a trait bound (`fn run<C: Compute>(c: C, n: i32)`) "
        "compiles but segfaults at runtime on glyim 0.10.0; the non-generic trait "
        "dispatch case is benchmarked instead.",
        "`glyim --with-stdlib` hello world: compiles in ~86 s wall (vs rustc ~0.2 s) "
        "on this machine and logs `Place::ty(): Deref on non-pointer type`; not "
        "included in the table because the per-run time dominates the harness.",
        "`sieve` at n=10000 or n=20000: glyim compile did not finish within 60 s "
        "(120 s) while rustc finished in < 1 s; the n=5000 version is benchmarked.",
    ]

    if args.json:
        args.json.parent.mkdir(parents=True, exist_ok=True)
        args.json.write_text(json.dumps(report, indent=2) + "\n")

    markdown = render_markdown(report)
    if args.markdown:
        args.markdown.parent.mkdir(parents=True, exist_ok=True)
        args.markdown.write_text(markdown)
    else:
        sys.stdout.write(markdown)


if __name__ == "__main__":
    main()
