#!/usr/bin/env python3
"""Where do test 2's repeated pressures come from? (A20 follow-up)

For the profiles that markpass marked by `repeat`, read their rows from the
filter output (markpass's input, which still has `filename`, `src_profile_no`
and `src_pass`) and count, per profile:

  n_rep    repeated levels, as test 2 counts them (row order, finite pres and
           temp, the same pres as the level before and temp >= 0.01 apart)
  cross    repeats whose two levels come from different source records (the
           merge put two records of one platform, time and position together)
  surface  repeats within 2 dbar of the profile's shallowest level
  bottom   repeats within 2 dbar of its deepest level
  records  source records (filename, src_profile_no) in the profile
  passes   the rows' src_pass values (`up` alone: a separated upcast)

Run from the pipeline root, after server_check_a20.sh:

  python3 server_check_a20_repeat.py [STEM ...]   (default: nrt_mo_gl cora_mo nrt_ar_gl cora_bo)
"""
import sys

import polars as pl

STEMS = sys.argv[1:] or ["nrt_mo_gl", "cora_mo", "nrt_ar_gl", "cora_bo"]
NEAR = 2.0  # dbar
pl.Config.set_tbl_rows(40)
pl.Config.set_tbl_cols(20)
pl.Config.set_tbl_width_chars(200)
pl.Config.set_fmt_str_lengths(40)


def check(stem):
    prof = (
        pl.read_csv(f"report/clean/markpass/{stem}.profiles.tsv", separator="\t",
                    infer_schema_length=0)
        .filter((pl.col("cast_pass") == "mixed") & pl.col("mixed_by").str.contains("repeat"))
        .select(pl.col("platform_code"), pl.col("profile_no").cast(pl.UInt32), "mixed_by",
                pl.col("n_repeat").cast(pl.Int64).alias("n_repeat_tsv"))
    )
    rows = (
        pl.scan_parquet(f"output/clean/filter/{stem}.parquet")
        .select("platform_code", pl.col("profile_no").cast(pl.UInt32), "pres", "temp",
                "filename", "src_profile_no", "src_pass")
        .with_row_index("row")
        .join(prof.lazy().select("platform_code", "profile_no"), on=["platform_code", "profile_no"],
              how="semi")
        .filter(pl.col("pres").is_finite() & pl.col("temp").is_finite())
        .sort("row")
        .collect()
    )
    g = ["platform_code", "profile_no"]
    rec = pl.col("filename") + pl.lit("#") + pl.col("src_profile_no").cast(pl.String)
    p, t = pl.col("pres").cast(pl.Float64), pl.col("temp").cast(pl.Float64)
    rep = (p == p.shift(1).over(g)) & ((t - t.shift(1).over(g)).abs() >= 0.01)
    rows = rows.with_columns(
        rep.fill_null(False).alias("rep"),
        (rec != rec.shift(1).over(g)).fill_null(False).alias("new_rec"),
        rec.alias("rec"),
        (p <= p.min().over(g) + NEAR).alias("near_top"),
        (p >= p.max().over(g) - NEAR).alias("near_bottom"),
    )
    per = (
        rows.group_by(g)
        .agg(
            pl.len().alias("n"),
            pl.col("rep").sum().alias("n_rep"),
            (pl.col("rep") & pl.col("new_rec")).sum().alias("cross"),
            (pl.col("rep") & pl.col("near_top")).sum().alias("surface"),
            (pl.col("rep") & pl.col("near_bottom")).sum().alias("bottom"),
            pl.col("rec").n_unique().alias("records"),
            pl.col("filename").n_unique().alias("files"),
            pl.col("src_pass").unique().sort().str.join(",").alias("passes"),
            pl.col("pres").min().alias("pres_min"),
            pl.col("pres").max().alias("pres_max"),
        )
        .join(prof, on=g)
    )
    bad = per.filter(pl.col("n_rep") != pl.col("n_repeat_tsv")).height
    print(f"\n===== {stem}: {per.height} profile(s) marked by repeat"
          f" ({bad} whose recount differs from the TSV's n_repeat)")
    print(
        per.group_by("mixed_by", "passes")
        .agg(
            pl.len().alias("profiles"),
            pl.col("n_rep").sum().alias("repeats"),
            (pl.col("cross").sum() / pl.col("n_rep").sum()).round(3).alias("cross_share"),
            (pl.col("surface").sum() / pl.col("n_rep").sum()).round(3).alias("surface_share"),
            (pl.col("bottom").sum() / pl.col("n_rep").sum()).round(3).alias("bottom_share"),
            (pl.col("records") > 1).sum().alias("multi_record"),
            (pl.col("files") > 1).sum().alias("multi_file"),
            pl.col("records").median().alias("med_records"),
            pl.col("n").median().alias("med_levels"),
        )
        .sort("profiles", descending=True)
    )
    print("Examples (repeat alone):")
    print(
        per.filter(pl.col("mixed_by") == "repeat")
        .sort("n_rep", descending=True)
        .select(g + ["passes", "records", "files", "n", "n_rep", "cross", "surface", "bottom",
                     "pres_min", "pres_max"])
        .head(12)
    )


for s in STEMS:
    check(s)
