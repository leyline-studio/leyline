#!/usr/bin/env python3
"""Rebuilds `places.tsv.gz` from GeoNames' dump (ADR 0179 §1).

Usage, from an empty working folder:

    curl -O https://download.geonames.org/export/dump/cities1000.zip
    curl -O https://download.geonames.org/export/dump/admin1CodesASCII.txt
    curl -O https://download.geonames.org/export/dump/countryInfo.txt
    unzip cities1000.zip
    python3 build-places.py . places.tsv.gz

One line per place: latitude, longitude (four decimals), name, first-level
division, country (English), tab-separated, sorted by latitude then
longitude. The gzip header carries no timestamp, so the same dump gives the
same bytes. GeoNames data is CC BY 4.0 (THIRD-PARTY-NOTICES.md).
"""

import gzip
import os
import sys


def clean(text):
    return " ".join(text.replace("\t", " ").split())


def main(source, output):
    countries = {}
    with open(os.path.join(source, "countryInfo.txt"), encoding="utf-8") as f:
        for line in f:
            if line.startswith("#"):
                continue
            fields = line.rstrip("\n").split("\t")
            countries[fields[0]] = clean(fields[4])

    divisions = {}
    with open(os.path.join(source, "admin1CodesASCII.txt"), encoding="utf-8") as f:
        for line in f:
            fields = line.rstrip("\n").split("\t")
            divisions[fields[0]] = clean(fields[1])

    rows = []
    with open(os.path.join(source, "cities1000.txt"), encoding="utf-8") as f:
        for line in f:
            fields = line.rstrip("\n").split("\t")
            latitude, longitude = float(fields[4]), float(fields[5])
            country_code, admin1 = fields[8], fields[10]
            rows.append(
                (
                    round(latitude, 4),
                    round(longitude, 4),
                    clean(fields[1]),
                    divisions.get(f"{country_code}.{admin1}", ""),
                    countries.get(country_code, country_code),
                )
            )
    rows.sort()
    text = "".join(f"{la:.4f}\t{lo:.4f}\t{n}\t{d}\t{c}\n" for la, lo, n, d, c in rows)
    with open(output, "wb") as out:
        with gzip.GzipFile(fileobj=out, mode="wb", compresslevel=9, mtime=0, filename="") as z:
            z.write(text.encode("utf-8"))
    print(f"{len(rows)} places written to {output}")


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit("usage: build-places.py <geonames-folder> <output.tsv.gz>")
    main(sys.argv[1], sys.argv[2])
