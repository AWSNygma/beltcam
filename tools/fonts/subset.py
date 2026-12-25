#!/usr/bin/env python3
"""Builds crates/beltcam-app/assets/cjk-subset.otf: Noto Sans CJK TC (SIL OFL 1.1) cut down to
the characters the UI text uses. Run after changing crates/beltcam-app/src/i18n.rs.

Needs: pip install fonttools. Downloads the source font once into ~/.cache/beltcam-fonts/.
"""
import pathlib, re, subprocess, sys, urllib.request

ROOT = pathlib.Path(__file__).resolve().parents[2]
SRC_URL = "https://github.com/notofonts/noto-cjk/raw/main/Sans/OTF/TraditionalChinese/NotoSansCJKtc-Regular.otf"
cache = pathlib.Path.home() / ".cache" / "beltcam-fonts"
cache.mkdir(parents=True, exist_ok=True)
src = cache / "NotoSansCJKtc-Regular.otf"
if not src.exists():
    print("downloading", SRC_URL)
    urllib.request.urlretrieve(SRC_URL, src)

text = ""
for rs in (ROOT / "crates" / "beltcam-app" / "src").rglob("*.rs"):
    text += rs.read_text(encoding="utf-8")
chars = sorted({c for c in text if ord(c) > 0x7F})  # every non-ASCII character in the UI source
# Always include common punctuation and digits in full width so new strings rarely need a rebuild.
extra = "、。，．：；？！「」『』（）【】〜ー・…％＋－×÷＝０１２３４５６７８９"
chars = sorted(set(chars) | set(extra))
out = ROOT / "crates" / "beltcam-app" / "assets" / "cjk-subset.otf"
subprocess.check_call([sys.executable, "-m", "fontTools.subset", str(src), "--text=" + "".join(chars),
                       "--output-file=" + str(out), "--layout-features=*", "--no-hinting"])
print(f"{len(chars)} characters -> {out} ({out.stat().st_size // 1024} KiB)")
