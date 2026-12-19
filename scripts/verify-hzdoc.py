"""Verify Jin <-> Qi HZDC1 and context/1 using the unpacked Jin handoff."""
import argparse
import hashlib
import json
import re
import shutil
from pathlib import Path
import struct
import subprocess
import tempfile

root = Path(__file__).resolve().parents[1]
p = argparse.ArgumentParser()
p.add_argument("jin", type=Path)
p.add_argument("handoff", type=Path)
p.add_argument("--qi", type=Path, default=root / "native_bootstrap/out/qi-native.exe")
args = p.parse_args()
bundle, jin = args.handoff.resolve(), args.jin.resolve()
qi = args.qi.resolve()
db = jin / "assets/hanzi5_v55.hz5"
sample = bundle / "examples/hzdoc"
scene, soa, broken = [sample / f"scene{post}.hzdoc" for post in ("", "-soa", "-bad-crc")]
txt, ctx = sample / "scene.txt", sample / "scene.context.json"
image = bundle / "release-oss/assets/studio_v2_mc_64spp_1080p.png"
calls = 0


def run(*cmd, rc=0):
    global calls
    r = subprocess.run(cmd, capture_output=True, cwd=root, timeout=30)
    if r.returncode != rc:
        raise AssertionError((cmd, r.returncode, rc, r.stdout[:300], r.stderr[:300]))
    calls += 1
    return r.stdout


def hz(*cmd, **kwargs):
    return run(qi, "hzdoc", *cmd, **kwargs)


def query(doc, *keys):
    return json.loads(hz("query", doc, ctx, *keys))["candidates"]


def verify(work):
    checksum = (bundle / "SHA256SUMS").read_text(encoding="utf8").splitlines()
    for line in checksum:
        sha, path = line.split(maxsplit=1)
        f = (bundle / path).resolve()
        assert f.is_relative_to(bundle) and hashlib.sha256(f.read_bytes()).hexdigest() == sha
    # Build the exact reference supplied with the bundle. Jin's development
    # executable may change independently during an integration run.
    tool = work / "reference.exe"
    required = [Path("tools/hzdoc.lyi")]
    while required:
        f = required.pop()
        target = (work / f).resolve()
        if not target.is_relative_to(work):
            raise ValueError("Unexpected reference import")
        if target.exists():
            continue
        rel = target.relative_to(work)
        origin = bundle / rel if (bundle / rel).is_file() else jin / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(origin, target)
        for dep in re.findall(r'^import \w+ from "([^"]+)"', target.read_text(encoding="utf8"), re.M):
            required.append(rel.parent / dep)
    run(jin / "bin/lyi.exe", "build", work / "tools/hzdoc.lyi", "--opt=2", "-o", tool)
    print(run(qi, "--version").decode().split("(")[0], run(jin / "bin/lyi.exe", "--version").decode().strip())
    print(f"Verified {len(checksum)} bundle hashes; reference.exe sha256={hashlib.sha256(tool.read_bytes()).hexdigest()}")
    expected = (sample / "expected.jsonl").read_bytes()
    assert hz("batch", scene, broken, soa, rc=1) == expected
    assert run(tool, "batch", scene, broken, soa, rc=1) == expected
    assert not hz("decode", broken, rc=65)
    hz("info", broken, rc=65)
    prefix = work / "prefix.txt"
    prefix.write_bytes(b"HZDC1 plain text")
    assert hz("decode", prefix) == prefix.read_bytes()
    rows = list(map(json.loads, hz("batch", txt, work / "missing", soa, rc=1).splitlines()))
    assert rows[1] == {"index": 1, "ok": False, "error": 66}
    assert rows[0]["text"] == rows[2]["text"] == txt.read_bytes().decode()
    print("PASS ordered batch, isolated CRC 65 and missing file 66")
    for name, data in (("scene", txt.read_bytes()), ("empty", b""), ("control", b'\0\1"\n\t\\'),
                       ("bom", "\ufeff中文\r\n".encode()), ("long", ("中文" * 8192).encode()),
                       ("ext", ("𠀀🌧" * 1025).encode())):
        src = work / (name + ".txt")
        src.write_bytes(data)
        assert hz("decode", src) == data
        for wide in (False, True):
            target = work / (name + str(int(wide)))
            a, b = target.with_suffix(".qi.hzdoc"), target.with_suffix(".jin.hzdoc")
            hz("encode", src, a, *(["--soa"] if wide else []))
            run(tool, "pack", src, b, *([db] if wide else []))
            assert a.read_bytes() == b.read_bytes(), (name, wide)
            assert run(tool, "decode", a) == hz("decode", b) == data
            assert json.loads(hz("batch", b))["text"].encode() == data
            if name == "scene":
                assert a.read_bytes() == (soa if wide else scene).read_bytes()
    print("PASS 6 sources x plain/SoA, binary identity, both cross-decoders")
    for spelling in ("yínháng", "yin2hang2", "yin hang"):
        assert json.loads(hz("ime", spelling))["candidates"][0]["text"] == "银行"
    assert {"雨","语"} <= {i["text"] for i in json.loads(hz("ime", "yu3", "16"))["candidates"]}
    assert "行" in [i["text"] for i in json.loads(hz("ime", "wubi", "tf"))["candidates"]]
    assert query(soa, "xíng")[0]["start"] == 13 and query(soa, "háng")[0]["start"] == 18
    hz("ime", "yu3", "0", rc=64)
    for item in json.loads(ctx.read_bytes())["bindings"]:
        if "wubi" not in item:
            continue
        opts = ["wubi", item["wubi"]]
        ref = json.loads(run(tool, "find", scene, db, *opts))
        assert ref == json.loads(hz("find", scene, *opts))
        if not any(row["start"] == item["start"] for row in ref["candidates"]):
            print("DATA_DIFFERENCE", item["start"], item["text"], item["wubi"], "not at this position in Jin L1")
    for doc in (txt, scene, soa):
        assert hz("decode", doc) == txt.read_bytes()
        for keys, terms in [(("yu3",), ["雨", "语"]), (("YU", "weather"), ["雨"]),
                            (("yu2",), []), (("text", "行"), ["行", "行"]),
                            (("xing2",), ["行"]), (("hang2", "finance"), ["行"]),
                            (("wubi", "tfhh", "motion"), ["行"]), (("yin2hang2",), ["银行"]),
                            (("lü4 deng1",), ["绿灯"]), (("lu:4deng1",), ["绿灯"]),
                            (("text", "行", "--sense", "银行中的行"), ["行"])]:
            items = query(doc, *keys)
            assert [x["text"] for x in items] == terms, (doc, keys, items)
            assert all(x["can_execute"] is False for x in items)
            if "--sense" not in keys:
                mode = [] if keys[0] in ("text", "wubi") else ["pinyin"]
                orig = json.loads(run(tool, "query", scene, ctx, *mode, *keys))["candidates"]
                assert len(orig) == len(items)
                assert all(src.items() <= got.items() for src, got in zip(orig, items))
        assert [(x["start"], x["pinyin"]) for x in query(doc, "text", "行")] == [(13, "xing2"), (18, "hang2")]
        assert query(doc, "shui3di1")[0]["kind"] == "teaching"
        assert query(doc, "yu3", "speech")[0]["kind"] == "unverified"
        assert not query(doc, "text", "渲染图")[0]["image_verified"]
        verified = query(doc, "text", "渲染图", "--image", image)[0]
        assert verified["image_verified"] and verified["kind"] == "render"
        assert not hz("query", doc, ctx, "text", "渲染图", "--image", txt, rc=65)
        for key, word in [(("yin2hang2",), "银行"), (("shuidi",), "水滴"),
                          (("lü deng",), "绿灯"), (("wubi", "fghy"), "雨")]:
            got = json.loads(hz("find", doc, *key))
            mode = ["pinyin"] if len(key) == 1 else []
            assert got == json.loads(run(tool, "find", scene, db, *mode, *key))
            assert got["candidates"][0]["text"] == word
    index = work / "changed.json"
    for key, value in [("start", 3), ("start", -1), ("text", "语"), ("source", ""), ("schema", "hzdoc.context/2"),
                       ("text_sha256", "a"*64), ("image_sha256", "abc")]:
        obj = json.loads(ctx.read_bytes())
        dest = obj if key in obj else obj["bindings"][-1 if key == "image_sha256" else 0]
        dest[key] = value
        index.write_text(json.dumps(obj, ensure_ascii=False), encoding="utf8")
        assert not hz("query", soa, index, "yu", rc=65)
    obj = json.loads(ctx.read_bytes())
    obj["bindings"][0].update(kind="observation", source="传感器记录，测试夹具")
    index.write_text(json.dumps(obj, ensure_ascii=False), encoding="utf8")
    obs = json.loads(hz("query", scene, index, "yu", "weather"))["candidates"][0]
    assert obs["kind"] == "observation" and obs["can_execute"] is False
    print("PASS dictionary, tone, ambiguity, app/sense, scalar anchors, image digest, non-executable evidence")
    program = root / "examples/中文购物.qi"
    artifact = work / "source.lybc"
    run(qi, "build", "--no-cache", program, "-o", artifact)
    for wide in (False, True):
        doc = work / ("program" + str(int(wide)) + ".hzdoc")
        run(tool, "pack", program, doc, *([db] if wide else []))
        target = work / "document.lybc"
        run(qi, "build", "--no-cache", doc, "-o", target)
        assert artifact.read_bytes() == target.read_bytes()
        assert run(qi, "run", "--no-cache", doc).decode() == "免运费，应付金额为105元"
    bad = work / "bad.hzdoc"
    original = scene.read_bytes()
    variants = [original[:-1], original + b"x"]
    for offset in (0, 8, 16, 24, 32, 40, 48, 56, 64, 72, 80, 128):
        data = bytearray(original)
        struct.pack_into("<Q", data, offset, 2**63 - 1)
        variants.append(data)
    for variant in variants:
        bad.write_bytes(variant)
        assert not run(tool, "decode", bad, rc=65)
        assert not hz("decode", bad, rc=65)
        assert subprocess.run([qi, "check", "--no-cache", bad], capture_output=True).returncode != 0
    bad = work / "bad.HzDoC"
    bad.write_bytes(b"123")
    assert not hz("decode", bad, rc=65)
    invalid = work / "invalid.txt"
    invalid.write_bytes(b"\xed\xa0\x80")
    hz("encode", invalid, bad, rc=65)
    assert not hz("decode", invalid, rc=65)
    print("PASS identical compiler output, 14 corruptions, mixed-case extension, invalid UTF-8")
    print(f"PASS {calls} commands plus 14 source rejections")


with tempfile.TemporaryDirectory(prefix="qi-hz-") as d:
    verify(Path(d))
