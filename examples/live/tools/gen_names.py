"""Writes names-1158.16.txt: hash, handler RVA, name and signature of every native of the
1158.16 map (but the low-confidence ones), for the live console.

Usage: python -I gen_names.py <natives.json from nativedb> <natives-1158.16.txt> <out>

Only facts are taken from the native database: names, hashes and parameter types.
"""
import json
import sys

db_path, map_path, out_path = sys.argv[1:4]
db = json.load(open(db_path, encoding="utf-8"))
mapped = {}
for line in open(map_path, encoding="utf-8"):
    if line.startswith("#"):
        continue
    p = line.split()
    if len(p) >= 3 and p[2] != "low":
        mapped[int(p[0], 16)] = p[1]

rows = []
for ns in db.values():
    for h, n in ns.items():
        h = int(h, 16)
        if h in mapped:
            ps = n.get("params", [])
            ret = n.get("return_type", "void").replace(" ", "~")
            types = ",".join(p["type"].replace(" ", "~") for p in ps) or "-"
            sig = n.get("return_type", "void") + " (" + ", ".join(f"{p['type']} {p['name']}" for p in ps) + ")"
            rows.append((n["name"], h, mapped[h], ret, types, sig))

rows.sort()
with open(out_path, "w", encoding="utf-8", newline="\n") as f:
    f.write("# name  hash  handler-rva  return-type  parameter-types (~ for a space, - for none)  signature  (GTA V Enhanced 1.0.1158.16)\n")
    for name, h, rva, ret, types, sig in rows:
        f.write(f"{name} {h:016X} {rva} {ret} {types} {sig}\n")
print(f"{len(rows)} natives written")
