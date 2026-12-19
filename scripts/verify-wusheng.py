"""Opt-in Windows integration with the local Wusheng GPU engine. No network or bus."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import wave

ROOT = Path(__file__).resolve().parents[1]
p = argparse.ArgumentParser()
p.add_argument("wu", type=Path)
p.add_argument("jin", type=Path)
p.add_argument("handoff", type=Path)
p.add_argument("out", type=Path)
p.add_argument("--prosody-model", type=Path, help="Use a frozen WSPY2 bank on both paths")
p.add_argument("--qi", type=Path, default=ROOT / "native_bootstrap/out/qi-native.exe")
args = p.parse_args()
wu, jin, src, out = (x.resolve() for x in (args.wu, args.jin, args.handoff, args.out))
qi = args.qi.resolve()
if out == wu or out == jin or out.is_relative_to(wu) or out.is_relative_to(jin):
    raise ValueError("Use a fresh output directory outside the engine trees")
out.mkdir(parents=True, exist_ok=False)
scene = src / "examples/hzdoc"
exe = out / "trace.exe"
models = [wu / "models/f5_vocos" / s for s in
          ("f5_v1_int8.wsf5", "vocos24k_fp16.wsvoc", "f5_vocab.txt")]
ref = out / "speaker.wav"
bank = out / "frozen.wshsrc"
shutil.copyfile(wu / "data/raw/aishell3/train/wav/SSB0011/SSB00110003.wav", ref)
shutil.copyfile(wu / "models/hsrc/wusheng_acoustic_hsrc8.wshsrc", bank)
fusion = out / "wusheng_v4_native.lybc"
models.extend([bank, ref, wu / "data/hanzi5_v55.hz5",
               wu / "models/asr/sensevoice_q4.wsasr", wu / "qi/ws_zh_tn_v32.lybc"])
vocab = (wu / "models/f5_vocos/f5_vocab.txt").read_text(encoding="utf8").splitlines()


def digest(data):
    return hashlib.sha256(data).hexdigest()


def fingerprints():
    return {f.name: digest(f.read_bytes()) for f in models}


def run(name, cmd, cwd=wu, expected_rc=0):
    print(name, flush=True)
    r = subprocess.run(cmd, cwd=cwd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=600)
    (out / (name + ".log")).write_bytes(r.stdout)
    if r.returncode != expected_rc:
        raise RuntimeError(f"{name} exited {r.returncode}\n{r.stdout[-1200:].decode('utf8','replace')}")
    return r.stdout


# Instrument only the private build. Record the exact front-end IDs including
# the reference and prosody segments, and bytes actually read by the engine.
trace = out / "jin"
trace.mkdir()
for f in (wu / "jin").glob("*.lyi"):
    shutil.copyfile(f, trace / f.name)
main = trace / "wusheng_v6_omni.lyi"
original = main.read_bytes()
code = original.decode("utf8")
for needle, insert in [
    ("tids_v, 1020, tok_st24)", r'''
    write_stdout("QI_TOKENS=")
    var trace_i: Int = 0
    while trace_i < nt do
        write_stdout(int_bytes(load_u32(tids_v,trace_i*4)))
        write_stdout(",")
        trace_i = trace_i + 1
    end
    write_stdout("\n")'''),
    ("gen_txt = script.read_script(v, 16384)", r'''
            write_stdout("QI_BEGIN\n")
            write_stdout(gen_txt)
            write_stdout("\nQI_END\n")'''),
    ("var raw_jobs: Bytes = script.read_script(batch_file, 4194304)", r'''
    write_stdout("QI_BEGIN\n")
    write_stdout(raw_jobs)
    write_stdout("\nQI_END\n")''')
]:
    if code.count(needle) != 1:
        raise ValueError("Wusheng instrumentation point changed: " + needle)
    code = code.replace(needle, needle + insert)
main.write_bytes(code.encode("utf8"))
before = fingerprints()
for dest in (fusion, exe):
    if dest.resolve().parent != out or dest.exists():
        raise ValueError("Refusing to overwrite an existing file or build outside the run directory")
run("fusion", [qi, "build", "--no-cache", wu / "qi/wusheng_v4_native.qi", "-o", fusion], ROOT)
run("build", [jin / "bin/lyi.exe", "build", main, "--opt=2", "--fuse-qi", fusion, "-o", exe], jin)
if before != fingerprints():
    raise RuntimeError("The input model files changed during the build")
models.append(fusion)
params = ["--steps", "16", "--seed", "42", "--speed", "1", "--lufs", "-15.5",
          "--strict", "0", "--hsrc", str(bank), "--hsrc-strength", "350",
          "--batch", "4", "--preview", "0"]
if args.prosody_model:
    prosody = out / "frozen.wspy"
    shutil.copyfile(args.prosody_model, prosody)
    models.append(prosody)
    params.extend(["--prosody", "1", "--prosody-model", str(prosody)])
else:
    params.extend(["--prosody", "0"])
report = {"qi": subprocess.check_output([qi, "--version"]).decode().split(" (")[0],
          "jin": subprocess.check_output([jin / "bin/lyi.exe", "--version"]).decode().strip(),
          "model_sha256": fingerprints(), "engine_sha256": digest(original),
          "speaker": "SSB00110003", "params": [Path(x).name for x in params], "runs": {}}
for mode in ("single", "batch"):
    files = [out / f"{mode}{i}.wav" for i in range(1 if mode == "single" else 2)]
    if mode == "single":
        raw = scene / "scene.txt"
        doc = scene / "scene.hzdoc"
        command = [exe, "prosody-speak", "--ref", ref, "--out", files[0],
                   "--qc-rounds", "0", "--push-lianyi", "0", *params, "--text-file"]
    else:
        raw, doc = out / "jobs.tsv", out / "jobs.hzdoc"
        lines = [scene.joinpath("scene.txt").read_text(encoding="utf8").strip(),
                 "行人走到银行，雨落在绿灯旁。"]
        raw.write_bytes("".join(f"{ref}\t{f}\t{f.with_suffix('.json')}\t-\t0\t{s}\n"
                                for f, s in zip(files, lines)).encode())
        run("pack", [qi, "hzdoc", "encode", raw, doc, "--soa"], ROOT)
        command = [exe, "daemon", *params, "--batch-file"]
    expected = raw.read_bytes()
    decoded = out / f"{mode}.decoded"
    run(mode + "_decode", [qi, "hzdoc", "decode", doc, decoded], ROOT)
    assert decoded.read_bytes() == expected
    bad_rc = 14 if mode == "single" else 2
    rejected = run(mode + "_bad_crc", [*command, scene / "scene-bad-crc.hzdoc"], expected_rc=bad_rc)
    assert b"ERR_INVALID_HZDOC=1" in rejected and b"QI_TOKENS=" not in rejected
    assert not any(f.exists() for f in files)
    report[mode + "_bad_crc_exit"] = bad_rc
    results = []
    for fmt, path in (("utf8", raw), ("hzdoc", doc)):
        name = mode + "_" + fmt
        data = run(name, [*command, path])
        assert data.count(b"QI_BEGIN\n" + expected + b"\nQI_END\n") == 1
        tokens = re.findall(rb"QI_TOKENS=([0-9,]+)", data)
        assert len(tokens) >= len(files)
        phonetics = ["".join(vocab[int(i)-1] if int(i) else "<pad>"
                             for i in segment.rstrip(b",").split(b",")) for segment in tokens]
        assert "xing2 ren2" in " ".join(phonetics) and "yin2 hang2" in " ".join(phonetics)
        if mode == "batch":
            assert re.findall(rb"V7_JOB_RC=(\d+)", data) == [b"0", b"0"]
        audio = []
        for f in files:
            with wave.open(str(f), "rb") as wav:
                frames = wav.readframes(wav.getnframes())
                assert len(frames) > 0 and any(frames) and wav.getframerate() == 48000
                audio.append({"rate": wav.getframerate(), "frames": wav.getnframes(),
                              "pcm_sha256": digest(frames), "wav_sha256": digest(f.read_bytes())})
            f.rename(out / f"{fmt}_{f.name}")
        result = {"xing2_ren2": True, "yin2_hang2": True, "decoded_sha256": digest(expected), "bytes": len(expected),
                  "tokens_sha256": digest(b"\n".join(tokens)),
                  "ids": sum(t.count(b",") for t in tokens), "audio": audio}
        results.append(result)
        report["runs"][name] = {"file_bytes": path.stat().st_size, **result}
        (out / "report.json").write_text(json.dumps(report, indent=2), encoding="utf8")
    report[mode + "_equal"] = results[0] == results[1]
report["models_unchanged"] = report["model_sha256"] == fingerprints()
(out / "report.json").write_text(json.dumps(report, indent=2), encoding="utf8")
if not all(report[k] for k in ("single_equal", "batch_equal", "models_unchanged")):
    raise RuntimeError("Mismatch, see report.json")
print("PASS", out / "report.json")
