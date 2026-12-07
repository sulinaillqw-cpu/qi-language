"""Stage the existing C# implementation and the pilot adapter, without building.

The controller owns all dotnet restore/build/run calls so caches are serialized.
Every original file is preserved byte-for-byte under originals/ and identified
beside the active compilation inputs in build-receipt.json.
"""

import argparse
import hashlib
import json
from pathlib import Path
import shutil
import sys


HERE = Path(__file__).resolve().parent
ORIGINAL = HERE.parents[1] / "csharp"
DOTNET = "C:/Program Files/dotnet/dotnet.exe"
FILES = (
    "Program.cs", "SqliteStore.cs", "SqliteFixtures.cs",
    "InspectionComparison.csproj", "packages.lock.json", "global.json",
)


def identity(path):
    payload = path.read_bytes()
    return {"path": str(path.resolve()), "bytes": len(payload),
            "sha256": hashlib.sha256(payload).hexdigest()}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--stage", required=True, type=Path,
                        help="Absolute, not-yet-existing directory owned by the controller")
    parser.add_argument("--stage-only", action="store_true",
                        help="Required: no restore/build is permitted in this helper")
    args = parser.parse_args()
    if not args.stage_only:
        parser.error("--stage-only is required; the controller runs dotnet separately")
    if not args.stage.is_absolute():
        parser.error("--stage must be absolute")
    stage = args.stage.resolve()
    if stage.exists():
        parser.error("stage already exists; refusing to overwrite")

    # Check all source identities before creating anything in the new stage.
    source_identities = {name: identity(ORIGINAL / name) for name in FILES}
    adapter_identity = identity(HERE / "Adapter.cs")
    project = (ORIGINAL / "InspectionComparison.csproj").read_bytes()
    if b"<TargetFramework>net9.0</TargetFramework>" not in project:
        raise RuntimeError("original TargetFramework is no longer net9.0")
    if b'Include="Microsoft.Data.Sqlite" Version="9.0.13"' not in project:
        raise RuntimeError("original Microsoft.Data.Sqlite pin has changed")
    sdk = json.loads((ORIGINAL / "global.json").read_text(encoding="utf-8-sig"))
    if sdk["sdk"] != {"version": "9.0.311", "rollForward": "disable"}:
        raise RuntimeError("original SDK pin has changed")

    stage.mkdir(parents=True, exist_ok=False)
    (stage / "originals").mkdir()
    copied = []
    for name in FILES:
        source = ORIGINAL / name
        preserved = stage / "originals" / (name + ".original")
        active = stage / name
        shutil.copyfile(source, preserved)
        shutil.copyfile(source, active)
        change = None
        if name == "Program.cs":
            before = b"private static Snapshot SnapshotValue(JsonElement value)"
            after = b"internal static Snapshot SnapshotValue(JsonElement value)"
            payload = active.read_bytes()
            if payload.count(before) != 1:
                raise RuntimeError("SnapshotValue visibility patch is not unique")
            active.write_bytes(payload.replace(before, after, 1))
            change = {"before": before.decode(), "after": after.decode(),
                      "reason": "Reuse original business validation/sorting on pre-parsed import JSON"}
        elif name == "InspectionComparison.csproj":
            before = b"<OutputType>Exe</OutputType>"
            after = before + b"\n    <StartupObject>InspectionComparison.Adapter</StartupObject>"
            payload = active.read_bytes()
            if payload.count(before) != 1 or b"<StartupObject>" in payload:
                raise RuntimeError("StartupObject patch is not unique")
            active.write_bytes(payload.replace(before, after, 1))
            change = {"before": before.decode(), "after": after.decode(),
                      "reason": "Select new adapter entry point while preserving original Program.Main"}
        copied.append({"name": name, "source": source_identities[name],
                       "preserved_original": identity(preserved),
                       "active": identity(active), "change": change})
    shutil.copyfile(HERE / "Adapter.cs", stage / "Adapter.cs")
    receipt = {
        "schema_version": 1, "implementation": "csharp", "stage_only": True,
        "stage": str(stage), "dotnet_executed": False,
        "dotnet_executable": DOTNET, "sdk": sdk, "target_framework": "net9.0",
        "provider_dependency": {"package": "Microsoft.Data.Sqlite", "version": "9.0.13"},
        "files": copied, "adapter_source": adapter_identity,
        "adapter_staged": identity(stage / "Adapter.cs"),
        "staging_script": identity(Path(__file__)),
        "controller_commands": [
            [DOTNET, "restore", str(stage / "InspectionComparison.csproj"), "--locked-mode"],
            [DOTNET, "build", str(stage / "InspectionComparison.csproj"), "-c", "Release", "--no-restore"],
        ],
        "controller_working_directory": str(stage),
        "compiled_entry": str(stage / "bin" / "Release" / "net9.0" / "InspectionComparison.dll"),
    }
    (stage / "build-receipt.json").write_text(
        json.dumps(receipt, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({"status": "staged", "stage": str(stage),
                      "receipt": str(stage / "build-receipt.json"), "dotnet_executed": False},
                     ensure_ascii=False))
    return 0


if __name__ == "__main__":
    sys.exit(main())
