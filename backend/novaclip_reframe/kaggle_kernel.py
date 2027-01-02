# NovaClip — Kaggle face-tracking kernel (script pushed via Kaggle API).
# Downloads the job bundle from a signed, expiring URL on the NovaClip server,
# runs the SAME auto_reframe.py engine used in Colab (YOLO11n-seg + ByteTrack
# + MediaPipe) in --tracking-only mode per segment, and writes
# tracking_multi.json to the kernel output (downloaded back by the server).
import json
import os
import subprocess
import sys
import urllib.request
import zipfile

BUNDLE_URL = "__BUNDLE_URL__"
WORK = "/kaggle/working" if os.path.isdir("/kaggle/working") else "."
BUNDLE_DIR = os.path.join(WORK, "bundle")
ENGINE_DIR = os.path.join(WORK, "novaclip_reframe")
RAW = "https://raw.githubusercontent.com/Yusufdydx/novaclip/diet/backend/novaclip_reframe"


def sh(cmd, **kw):
    print("+", " ".join(cmd), flush=True)
    return subprocess.run(cmd, check=True, **kw)


def main():
    subprocess.run([sys.executable, "-m", "pip", "install", "-q",
                    "ultralytics", "opencv-python-headless", "scenedetect", "mediapipe"], check=True)
    os.makedirs(BUNDLE_DIR, exist_ok=True)
    os.makedirs(ENGINE_DIR, exist_ok=True)
    zpath = os.path.join(WORK, "bundle.zip")
    urllib.request.urlretrieve(BUNDLE_URL, zpath)
    with zipfile.ZipFile(zpath) as z:
        z.extractall(BUNDLE_DIR)
    for name in ("auto_reframe.py", "yolo11n-seg.pt"):
        urllib.request.urlretrieve(f"{RAW}/novaclip_reframe/{name}" if name.endswith(".py") else f"{RAW}/{name}",
                                   os.path.join(ENGINE_DIR, name))
    with open(os.path.join(BUNDLE_DIR, "manifest.json")) as f:
        manifest = json.load(f)
    preset = manifest.get("preset") or "talking_head"
    layout = manifest.get("layout") or "single"
    skip = int(manifest.get("frame_skip") or 1)

    def empty_tracks(seg):
        return {"kind": "novaclip_tracking", "frames": [], "fps": 30,
                "width": seg.get("width"), "height": seg.get("height"),
                "frames_with_subject": 0,
                "note": "no tracks file from engine (likely no subject) - static fallback"}

    def run_one(inp, out_json):
        if skip > 1:
            dec = inp.rsplit(".", 1)[0] + "_dec.mp4"
            sh(["ffmpeg", "-y", "-i", inp, "-vf", f"fps={30 / skip}", "-an", dec])
            inp = dec
        sh(["python", "auto_reframe.py", inp, os.path.join(WORK, "tracked_unused.mp4"),
            "--seg-model", "yolo11n-seg.pt", "--preset", str(preset),
            "--layout", str(layout), "--video-encoder", "libx264",
            "--tracking-only", "--tracks-out", out_json], cwd=ENGINE_DIR)

    multi = {"kind": "novaclip_tracking_multi", "version": 1, "segments": {}}
    tracks_dir = os.path.join(WORK, "tracks")
    os.makedirs(tracks_dir, exist_ok=True)
    for seg in manifest.get("segments", []):
        sid = seg["id"]
        fpath = os.path.join(BUNDLE_DIR, seg["file"])
        out = os.path.join(tracks_dir, f"{sid}.json")
        print(f"=== {sid} ({seg.get('kind')}) ===", flush=True)
        try:
            run_one(fpath, out)
        except subprocess.CalledProcessError as e:
            print(f"WARNING: engine failed for {sid} (exit {e.returncode}) - empty tracks, continuing.")
            multi["segments"][sid] = empty_tracks(seg)
            continue
        if os.path.exists(out):
            with open(out) as f:
                multi["segments"][sid] = json.load(f)
        else:
            print(f"WARNING: no tracks for {sid} (likely no subject) - empty tracks.")
            multi["segments"][sid] = empty_tracks(seg)
        with open(os.path.join(WORK, "tracking_multi.json"), "w") as f:
            json.dump(multi, f)
    with open(os.path.join(WORK, "tracking_multi.json"), "w") as f:
        json.dump(multi, f)
    print(f"Done: {len(multi['segments'])} segments -> tracking_multi.json")


main()
