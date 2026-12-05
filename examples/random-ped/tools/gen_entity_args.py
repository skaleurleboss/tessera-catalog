"""Writes entity-args-1158.16.txt: for each native of the 1158.16 map that takes a ped or an
entity, its hash and a bit mask of those argument slots (bit i = argument i).

Usage: python -I gen_entity_args.py <natives.json from nativedb> <natives-1158.16.txt> <out>

Only facts are taken from the native database (hashes and parameter types); every
parameter there is one 8-byte slot of the call (vectors are listed as three floats).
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
        mapped[int(p[0], 16)] = p[2]

rows = []
for ns in db.values():
    for h, n in ns.items():
        h = int(h, 16)
        if h not in mapped:
            continue
        mask = 0
        for i, p in enumerate(n.get("params", [])):
            if p["type"] in ("Ped", "Entity") and i < 32:
                mask |= 1 << i
        if mask:
            rows.append((h, mask, n["name"]))

rows.sort()
with open(out_path, "w", encoding="utf-8", newline="\n") as f:
    f.write("# hash  mask-of-ped/entity-argument-slots  name  (GTA V Enhanced 1.0.1158.16)\n")
    for h, mask, name in rows:
        f.write(f"{h:016X} {mask:08x} {name}\n")
print(f"{len(rows)} natives written")
