"""Film Emulation: converts fotufilm's film profiles into the compact profiles Milan Pro ships.

    python -I tools/film-profiles.py <fotufilm-engine>/Sources/FotufilmCore/Stocks crates/milan-engine/assets/film-profiles

The input is the 47 runtime film profiles of fotufilm-engine (https://github.com/DhaliwalX/fotufilm-engine,
`Sources/FotufilmCore/Stocks/`, listed in its `licenses/FILM-PROFILES.json`), Copyright 2026 MUAStudio Inc., licensed
under CC BY-SA 4.0 and credited to Fotufilm (https://fotufilm.com). The output is an adaptation of them and stays
under CC BY-SA 4.0 (`crates/milan-engine/assets/film-profiles/LICENSE` and `NOTICE.txt` say what changed). This
script itself is part of Milan Pro (MIT); it copies no data of its own.

What it changes: it keeps only the fields Milan's Film Emulation renders from (the spectral record, the
characteristic curves and their development conditions, the coupler, grain, halation and emulsion-diffusion fields)
and drops the rest (Layered Transport, edge printing, crystal grain population, estimated halation profiles,
reciprocity tables, the legacy RGB sensitivity matrix); it rounds every number to 6 significant digits; and it adds
nothing. Keys keep fotufilm's names.
"""
import json
import os
import sys

KEEP = [
    "schemaVersion", "id", "name", "subtitle", "nativeFormatID", "referenceIlluminantKelvin", "sensitivityFloor",
    "spectral", "curves", "flare", "emulsionDiffusionMM", "emulsionDiffusionSecondaryMM",
    "emulsionDiffusionPrimaryShare", "couplerInhibition", "couplerReleaseGamma", "couplerReleaseKappa",
    "couplerDiffusionMM", "adjacencyStrength", "adjacencyRadiusMM", "grainStrength", "grainSizeMM",
    "grainLayerWeights", "grainLumaCorrelation", "grainMottleShare", "grainMottleSizeRatio", "grainLayerSizeRatio",
    "grainDensityLaw", "grainDensityProfile", "grainReversalProfile", "grainFogDensity", "granularityReadDensity",
    "halationStrength", "halationLookScale", "halationHazeMM", "halationReturnMatrix", "paperCurve",
    "paperMidDensity", "isMonochrome", "isReversal", "isReflectionPrint", "nativePrintMedium",
]
CONDITION_KEEP = ["label", "stops", "curves", "grainStrength", "grainSizeMM", "grainLayerWeights", "grainFogDensity",
                  "couplerScale"]


def rounded(v):
    if isinstance(v, bool) or v is None or isinstance(v, str):
        return v
    if isinstance(v, int):
        return v
    if isinstance(v, float):
        if v == 0.0:
            return 0
        r = float(f"{v:.6g}")
        return int(r) if r.is_integer() and abs(r) < 1e15 else r
    if isinstance(v, list):
        return [rounded(x) for x in v]
    if isinstance(v, dict):
        return {k: rounded(x) for k, x in v.items()}
    raise TypeError(type(v))


def convert(d):
    out = {k: d[k] for k in KEEP if k in d}
    dev = d.get("development")
    if dev and dev.get("conditions"):
        out["development"] = {"conditions": [{k: c[k] for k in CONDITION_KEEP if k in c} for c in dev["conditions"]]}
    return rounded(out)


def main(src, dst):
    manifest = os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(src)))), "licenses",
                            "FILM-PROFILES.json")
    names = sorted(json.load(open(manifest, encoding="utf-8")).keys()) if os.path.exists(manifest) else sorted(
        f[:-5] for f in os.listdir(src) if f.endswith(".json") and not f.startswith("example-"))
    os.makedirs(dst, exist_ok=True)
    for n in names:
        d = json.load(open(os.path.join(src, n + ".json"), encoding="utf-8"))
        with open(os.path.join(dst, n + ".json"), "w", encoding="utf-8", newline="\n") as f:
            json.dump(convert(d), f, separators=(",", ":"), ensure_ascii=False)
            f.write("\n")
    print(f"{len(names)} profiles written to {dst}")


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
