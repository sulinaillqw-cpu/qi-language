"""Independently check saved measurements and summarize repeated endpoints."""

import argparse
import hashlib
import json
from pathlib import Path
import re


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def audit(directory):
    report = json.loads((directory / "result.json").read_text(encoding="utf-8"))
    errors = []
    endpoints = []
    if report["status"] != "passed":
        errors.append("Measurement did not finish with passed status")
    if report["qi_sha256"] != report["qi_sha256_after"] or digest(Path(report["qi_path"])) != report["qi_sha256"]:
        errors.append("CLI identity changed")
    if digest(directory / "runner.py") != report["runner_sha256"]:
        errors.append("Saved runner identity mismatch")
    cache = {}
    for probe in report["probes"]:
        if digest(Path(probe["source"])) != probe["source_sha256"]:
            errors.append(f"Source identity mismatch: {probe['name']}")
        streams = [(directory / probe[key]).read_text(encoding="utf-8")
                   for key in ("stdout_log", "stderr_log")]
        decoded = []
        for stream in streams:
            try:
                decoded.append(json.loads(stream))
            except ValueError:
                pass
        if probe["metrics"] not in decoded:
            errors.append(f"Metrics not present in saved process streams: {probe['name']}")
        if not probe["success"] and not probe["budget_failure"]:
            errors.append(f"Unexpected process outcome: {probe['name']}")
        if probe["timed_out"]:
            errors.append(f"Outer process timeout: {probe['name']}")
        if probe["key_shape"]["kind"] == "string":
            source = Path(probe["source"]).read_text(encoding="utf-8")
            match = re.search(r'return (".*") \+ int_to_string\(100000 \+ id\)', source)
            prefix = json.loads(match.group(1))
            for sample_id in (0, probe["entries"] * 2):
                value = prefix + str(100000 + sample_id)
                shape = probe["key_shape"]
                if len(value.encode("utf-8")) != shape["key_utf8_bytes"] or len(value) != shape["key_unicode_scalars"]:
                    errors.append(f"String size mismatch: {probe['name']}")
        cache.setdefault((probe["key"], probe["phase"], probe["entries"]), []).append(probe)
    for boundary in report["boundaries"]:
        if boundary["status"] != "stable_observed_bracket":
            errors.append(f"Unstable or incomplete bracket: {boundary}")
            continue
        low = boundary["largest_observed_success_candidate"]
        high = boundary["first_observed_failure_candidate"]
        if high != low + 1:
            errors.append(f"Nonadjacent candidate endpoints: {boundary}")
        row = {"key": boundary["key"], "phase": boundary["phase"], "success_n": low, "failure_n": high}
        for name, size in (("success", low), ("failure", high)):
            probes = cache[(boundary["key"], boundary["phase"], size)]
            repeated = [p for p in probes if p["label"].startswith("endpoint-")]
            if len(repeated) != report["sampling"]["endpoint_repeats"]:
                errors.append(f"Missing endpoint repeats: {boundary['key']} {boundary['phase']} n={size}")
            if not all(p["success"] if name == "success" else p["budget_failure"] for p in probes):
                errors.append(f"Inconsistent endpoint results: {boundary['key']} {boundary['phase']} n={size}")
            usages = [p["metrics"]["usage"] for p in probes]
            if any(usage != usages[0] for usage in usages):
                errors.append(f"Repeated usage differs: {boundary['key']} {boundary['phase']} n={size}")
            row[name] = {"probe_count": len(probes), "endpoint_repeat_count": len(repeated),
                "usage": usages[0], "error_code": probes[0]["error_code"], "limit_kind": probes[0]["limit_kind"],
                "error": probes[0]["metrics"].get("error"),
                "process_ms_min": min(p["process_elapsed_ms"] for p in probes),
                "process_ms_max": max(p["process_elapsed_ms"] for p in probes)}
        for size in range(max(1, low - 2), high + 3):
            if size in (low, high):
                continue
            probes = cache[(boundary["key"], boundary["phase"], size)]
            repeated = [p for p in probes if p["label"].startswith("neighbor-")]
            if len(repeated) != 3:
                errors.append(f"Missing neighbor repeats: {boundary['key']} {boundary['phase']} n={size}")
        endpoints.append(row)
    result = {"status": "passed" if not errors else "failed", "requirements_version": 385, "change_event": 384,
        "source_report": str(directory / "result.json"), "source_report_sha256": digest(directory / "result.json"),
        "audit_runner_sha256": digest(Path(__file__)), "probe_count": len(report["probes"]),
        "successful_probes": sum(p["success"] for p in report["probes"]),
        "expected_budget_failures": sum(p["budget_failure"] for p in report["probes"]),
        "bracket_count": len(endpoints), "errors": errors, "endpoints": endpoints}
    (directory / "audit.json").write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({k: v for k, v in result.items() if k != "endpoints"}, ensure_ascii=False))
    for row in endpoints:
        print(row["key"], row["phase"], f"{row['success_n']}/{row['failure_n']}",
              row["success"]["usage"]["instructions"], row["success"]["usage"]["value_work"],
              row["failure"]["usage"]["instructions"], row["failure"]["usage"]["value_work"],
              row["failure"]["error_code"], row["failure"]["limit_kind"])
    if errors:
        raise SystemExit(1)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    audit(parser.parse_args().directory.resolve())
