"""Measure complete Map workloads with the frozen 382 CLI's unchanged profile.

The runner never builds Rust or changes compiler/runtime settings. Every probe has
its own reproducible Qi project. Adjacent observations are repeated and described
as workload-specific observations, not universal capacity guarantees.
"""

from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import subprocess
import time


HERE = Path(__file__).resolve().parent
REPOSITORY = HERE.parent.parent
KEYS = ("pair2", "nested8", "ascii16", "ascii1024", "ascii8192", "unicode1024")
PHASES = ("insert", "lookup", "update", "remove")
GRID = (1, 4, 10, 25, 50, 100, 200, 400, 800, 1200, 1600, 2200)
FROZEN_CLI_SHA256 = "475d9b9a0b7ca27b10f87a28bd35a79123fdc551b9455047830adf161cb657c4"


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def save_json(path: Path, value: object) -> None:
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


def key_definition(kind: str) -> tuple[str, str, dict]:
    if kind == "pair2":
        return "Pair", """struct Pair {
    prefix: Int
    id: Int
}
fun make_key(id: Int) -> Pair { return Pair(prefix: 7, id: id) }
""", {"kind": "nominal_struct", "struct_nodes": 1, "field_slots": 2,
       "int_leaves": 2, "maximum_struct_depth": 1, "varying_leaf": "id"}
    if kind == "nested8":
        return "WideKey", """struct Block {
    a: Int
    b: Int
    c: Int
    d: Int
}
struct WideKey {
    left: Block
    right: Block
}
fun make_key(id: Int) -> WideKey {
    return WideKey(
        left: Block(a: 1, b: 2, c: 3, d: 4),
        right: Block(a: 5, b: 6, c: 7, d: id)
    )
}
""", {"kind": "nominal_nested_struct", "struct_nodes": 3, "field_slots": 10,
       "int_leaves": 8, "maximum_struct_depth": 2, "varying_leaf": "right.d"}
    if kind == "unicode1024":
        prefix = "汉" * 339 + "a"
    else:
        prefix = "a" * (int(kind.removeprefix("ascii")) - 6)
    first = prefix + "100000"
    metadata = {
        "kind": "string", "key_utf8_bytes": len(first.encode("utf-8")),
        "key_unicode_scalars": len(first), "prefix_utf8_bytes": len(prefix.encode("utf-8")),
        "prefix_unicode_scalars": len(prefix), "suffix": "six ASCII decimal digits",
        "construction": "prefix literal + int_to_string(100000 + id)",
        "suffix_id_domain": [0, 899999],
    }
    literal = json.dumps(prefix, ensure_ascii=False)
    return "String", f"fun make_key(id: Int) -> String {{ return {literal} + int_to_string(100000 + id) }}\n", metadata


def make_source(kind: str, phase: str, size: int) -> tuple[str, dict]:
    key_type, definitions, metadata = key_definition(kind)
    # All source workloads include key construction and the same build/check stage.
    body = f"""    let entries = Map<{key_type},Int>()
    for id in 0..{size} {{ entries = map_put(entries, make_key(id), id) }}
    assert(map_length(entries) == {size})
    assert(map_get(entries, make_key(0), -1) == 0)
    assert(map_get(entries, make_key({size - 1}), -1) == {size - 1})
    assert(map_get(entries, make_key({size}), -1) == -1)
    assert(!map_contains(entries, make_key({size})))
"""
    if phase == "lookup":
        body += f"""    for iteration in 0..{size} {{
        assert(map_get(entries, make_key({size - 1}), -1) == {size - 1})
        assert(map_get(entries, make_key({size} + iteration), -1) == -1)
    }}
"""
    elif phase == "update":
        body += f"""    let changed = entries
    for iteration in 0..{size} {{ changed = map_put(changed, make_key({size - 1}), -iteration - 1) }}
    assert(map_length(changed) == {size})
    assert(map_get(changed, make_key({size - 1}), 0) == -{size})
    assert(map_get(entries, make_key({size - 1}), -1) == {size - 1})
"""
    elif phase == "remove":
        body += f"""    let changed = entries
    for iteration in 0..{size} {{ changed = map_remove(changed, make_key({size} - iteration - 1)) }}
    assert(map_length(changed) == 0)
    assert(map_length(entries) == {size})
    assert(map_get(entries, make_key({size - 1}), -1) == {size - 1})
"""
    return definitions + "\nfun main() {\n" + body + "}\n", metadata


class Measurement:
    def __init__(self, args: argparse.Namespace):
        self.args = args
        self.output = Path(args.output).resolve()
        if self.output.exists():
            raise ValueError(f"Refusing to overwrite evidence directory: {self.output}")
        if self.output.parent != (REPOSITORY / "target" / "verification").resolve() or not self.output.name.startswith("continuation-385-map-"):
            raise ValueError("Output must be a new target/verification/continuation-385-map-* directory")
        self.output.mkdir(parents=True)
        self.qi = Path(args.qi).resolve()
        self.initial_sha = sha256(self.qi)
        if self.initial_sha != FROZEN_CLI_SHA256:
            raise ValueError("The measured CLI must be the frozen final 382 executable")
        baseline_path = REPOSITORY / "target/verification/language-continuation-382-map-v12-final/result.json"
        baseline = json.loads(baseline_path.read_text(encoding="utf-8-sig"))
        self.result = {
            "status": "running", "requirements_version": 385, "change_event": 384,
            "started_utc": dt.datetime.now(dt.timezone.utc).isoformat(),
            "qi_path": str(self.qi), "qi_sha256": self.initial_sha,
            "runner_path": str(Path(__file__).resolve()), "runner_sha256": sha256(Path(__file__)),
            "case_generator_version": 3,
            "platform": platform.platform(), "logical_cpu_count": os.cpu_count(),
            "cli_profile": baseline["profile"], "profile_reference": str(baseline_path),
            "list_profile": {"max_list_elements": 100000, "max_array_request_bytes": 67108864,
                             "checkpoint_batch_elements": 256},
            "lowering_profile": {"max_functions": 4096, "max_instructions": 100000,
                "max_type_slots": 100000, "max_text_bytes": 1048576, "max_pending_nodes": 100000,
                "max_workspace_bytes": 67108864, "max_work": 10000000},
            "preparation_profile": {"max_functions": 4096, "max_instructions": 100000,
                "max_type_slots": 100000, "max_stack_depth": 4096, "max_pending_nodes": 100000,
                "max_input_text_bytes": 16777216, "max_saved_state_slots": 1000000,
                "max_workspace_bytes": 268435456, "max_work": 100000000},
            "deadline_scope": "1000ms checked execution deadline begins after analysis/lowering/preparation",
            "command": [str(self.qi), "run", "--bounded", "--metrics"],
            "sampling": {"coarse_grid": GRID, "endpoint_repeats": args.repeats,
                         "neighbor_radius": 2, "neighbor_repeats": 3,
                         "scope": "Complete generated workloads; no universal or isolated-operation limit claim"},
            "boundaries": [], "probes": [], "compiler_or_unexpected_issues": [],
        }
        self.cache: dict[tuple[str, str, int], list[dict]] = {}
        version = subprocess.run([str(self.qi), "--version"], capture_output=True, encoding="utf-8", timeout=15)
        self.result["qi_version"] = {"exit_code": version.returncode, "stdout": version.stdout, "stderr": version.stderr}
        if version.returncode:
            raise RuntimeError("Frozen CLI version query failed")
        (self.output / "runner.py").write_bytes(Path(__file__).read_bytes())
        self.save()

    def save(self) -> None:
        save_json(self.output / "result.json", self.result)

    def probe(self, kind: str, phase: str, size: int, label: str) -> dict:
        project = HERE / "cases-v3" / kind / phase / f"n-{size:04}"
        source, metadata = make_source(kind, phase, size)
        source_path = project / "src/main.qi"
        source_path.parent.mkdir(parents=True, exist_ok=True)
        if source_path.exists() and source_path.read_text(encoding="utf-8") != source:
            raise ValueError(f"Existing generated source has changed: {source_path}")
        source_path.write_text(source, encoding="utf-8", newline="\n")
        manifest = project / "qi.toml"
        manifest_text = f'[project]\nname = "boundary_{kind}_{phase}_{size}"\n'
        if manifest.exists() and manifest.read_text(encoding="utf-8") != manifest_text:
            raise ValueError(f"Existing generated manifest has changed: {manifest}")
        manifest.write_text(manifest_text, encoding="utf-8", newline="\n")
        save_json(project / "case.json", {"key": kind, "phase": phase, "entries": size,
                  "key_shape": metadata, "source_sha256": sha256(source_path)})
        index = len(self.result["probes"]) + 1
        name = f"{index:04}-{kind}-{phase}-n{size}-{label}"
        started = time.perf_counter()
        try:
            process = subprocess.run(self.result["command"], cwd=project, capture_output=True,
                                     encoding="utf-8", errors="replace", timeout=15)
            stdout, stderr, exit_code = process.stdout, process.stderr, process.returncode
            timed_out = False
        except subprocess.TimeoutExpired as error:
            stdout = error.stdout or b""
            stderr = error.stderr or b""
            stdout = stdout.decode("utf-8", errors="replace") if isinstance(stdout, bytes) else stdout
            stderr = stderr.decode("utf-8", errors="replace") if isinstance(stderr, bytes) else stderr
            exit_code, timed_out = None, True
        elapsed = (time.perf_counter() - started) * 1000
        (self.output / f"{name}.stdout.log").write_text(stdout, encoding="utf-8")
        (self.output / f"{name}.stderr.log").write_text(stderr, encoding="utf-8")
        metrics = None
        for text in (stdout, stderr):
            try:
                candidate = json.loads(text)
                if candidate.get("metrics_format_version") == 1:
                    metrics = candidate
                    break
            except (ValueError, AttributeError):
                pass
        message = str(metrics.get("error", "")) if metrics else stderr
        code_match = re.search(r"\b(?:QI|LYI)\d{4}\b", message)
        limit_match = re.search(r"kind:\s*(\w+)", message)
        success = exit_code == 0 and metrics is not None and metrics.get("outcome") == "ok"
        budget_failure = (exit_code == 1 and metrics is not None and
                          metrics.get("outcome") == "runtime_error" and
                          bool(re.search(r"LimitExceeded|Deadline|deadline|Cancelled", message)))
        observation = {
            "name": name, "key": kind, "phase": phase, "entries": size, "label": label,
            "project": str(project), "source": str(source_path), "source_sha256": sha256(source_path),
            "key_shape": metadata, "exit_code": exit_code, "timed_out": timed_out,
            "process_elapsed_ms": round(elapsed, 4), "success": success,
            "budget_failure": budget_failure, "error_code": code_match.group() if code_match else None,
            "limit_kind": limit_match.group(1) if limit_match else None, "metrics": metrics,
            "stdout_log": f"{name}.stdout.log", "stderr_log": f"{name}.stderr.log",
        }
        self.result["probes"].append(observation)
        self.cache.setdefault((kind, phase, size), []).append(observation)
        if not success and not budget_failure:
            self.result["compiler_or_unexpected_issues"].append(observation)
        self.save()
        print(f"{kind:12} {phase:6} n={size:4} {label:12} "
              f"{'PASS' if success else observation['error_code'] or 'UNEXPECTED'} "
              f"{observation['limit_kind'] or ''}", flush=True)
        return observation

    def search(self, kind: str, phase: str) -> None:
        low, high = 0, None
        for size in GRID:
            observation = self.probe(kind, phase, size, "coarse")
            if observation["success"]:
                low = size
            elif observation["budget_failure"]:
                high = size
                break
            else:
                self.result["boundaries"].append({"key": kind, "phase": phase,
                    "status": "unexpected_issue", "first_issue_probe": observation["name"]})
                self.save()
                return
        if high is None:
            self.result["boundaries"].append({"key": kind, "phase": phase,
                "status": "right_censored", "largest_tested_success": low})
            self.save()
            return
        while low + 1 < high:
            middle = (low + high) // 2
            observation = self.probe(kind, phase, middle, "refine")
            if observation["success"]:
                low = middle
            elif observation["budget_failure"]:
                high = middle
            else:
                self.result["boundaries"].append({"key": kind, "phase": phase,
                    "status": "unexpected_issue", "first_issue_probe": observation["name"]})
                self.save()
                return
        # Alternate endpoints, then test both immediate neighborhoods. A repeat
        # includes a new CLI process and source compilation, not a reused VM.
        for repeat in range(self.args.repeats):
            for size in (low, high) if repeat % 2 == 0 else (high, low):
                if size:
                    self.probe(kind, phase, size, f"endpoint-{repeat + 1}")
        for size in sorted(set(range(max(1, low - 2), high + 3)) - {low, high}):
            for repeat in range(3):
                self.probe(kind, phase, size, f"neighbor-{repeat + 1}")
        endpoint_results = {str(size): [x["success"] for x in self.cache[(kind, phase, size)]]
                            for size in (low, high) if size}
        observed = sorted((size, values) for (key, mode, size), values in self.cache.items()
                          if key == kind and mode == phase)
        stable = all(all(x["success"] for x in values) if size <= low else
                     all(x["budget_failure"] for x in values) for size, values in observed)
        self.result["boundaries"].append({
            "key": kind, "phase": phase, "status": "stable_observed_bracket" if stable else "variable_observed_bracket",
            "largest_observed_success_candidate": low, "first_observed_failure_candidate": high,
            "endpoint_results": endpoint_results, "tested_sizes": [size for size, _ in observed],
            "successful_probe_count": sum(x["success"] for _, values in observed for x in values),
            "failed_probe_count": sum(x["budget_failure"] for _, values in observed for x in values),
            "failure_kinds": sorted({x["limit_kind"] or x["error_code"] or "unknown"
                for _, values in observed for x in values if x["budget_failure"]}),
        })
        self.save()

    def run(self) -> None:
        for kind in self.args.keys:
            for phase in self.args.phases:
                if self.args.smoke_only:
                    self.probe(kind, phase, 1, "source-smoke")
                else:
                    self.search(kind, phase)
        self.result["completed_utc"] = dt.datetime.now(dt.timezone.utc).isoformat()
        self.result["qi_sha256_after"] = sha256(self.qi)
        self.result["status"] = ("completed_with_issues" if self.result["compiler_or_unexpected_issues"]
                                 or self.result["qi_sha256_after"] != self.initial_sha else "passed")
        self.save()


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", required=True)
    parser.add_argument("--qi", default=str(REPOSITORY / "dist/qi-inspection-382/qi.exe"))
    parser.add_argument("--keys", nargs="+", choices=KEYS, default=KEYS)
    parser.add_argument("--phases", nargs="+", choices=PHASES, default=PHASES)
    parser.add_argument("--repeats", type=int, default=5)
    parser.add_argument("--smoke-only", action="store_true", help="Validate each generated workload once at n=1")
    args = parser.parse_args()
    if args.repeats < 3:
        parser.error("At least three endpoint repeats are required")
    Measurement(args).run()


if __name__ == "__main__":
    main()
