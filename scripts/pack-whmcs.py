"""Packt das WHMCS-Modul (modules/… + README.md) als Zip für den Download im Panel."""
import sys, os, zipfile
src, out = sys.argv[1], sys.argv[2]
os.makedirs(os.path.dirname(out), exist_ok=True)
with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
    for base, _, files in sorted(os.walk(src)):
        for f in sorted(files):
            path = os.path.join(base, f)
            rel = os.path.relpath(path, src)
            info = zipfile.ZipInfo(rel, date_time=(2026, 1, 1, 0, 0, 0))  # gleiche Zip bei gleichem Inhalt
            info.external_attr = 0o644 << 16
            info.compress_type = zipfile.ZIP_DEFLATED
            z.writestr(info, open(path, "rb").read())
print(out)
