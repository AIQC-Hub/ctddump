#!/usr/bin/env python3
"""Are the glider upcasts that test 2 marks one climb or several? (A20 follow-up)

For each separated upcast (`src_pass` up) that markpass marked by `repeat`,
take its downcast: the profile numbered just before it with the same platform,
time and position (the merge numbers an upcast right after its downcast).
Compare the two from the filter output:

  n          levels with a finite pres and temp
  rep_share  repeated levels (test 2's count) / n
  dT_med     median |temp difference| at a repeat (one climb sampled densely:
  dT_p90     a few hundredths at most; separate climbs: larger)
  dp_med     median step between successive distinct pressures
  span       pres_max - pres_min

Run from the pipeline root, after server_check_a20.sh:

  python3 server_check_a20_pairs.py [STEM ...]   (default: nrt_mo_gl cora_mo)
"""
import sys

import polars as pl

STEMS = sys.argv[1:] or ["nrt_mo_gl", "cora_mo"]
pl.Config.set_tbl_rows(30)
pl.Config.set_tbl_cols(30)
pl.Config.set_tbl_width_chars(250)
G = ["platform_code", "profile_no"]


def stats(rows):
    p, t = pl.col("pres").cast(pl.Float64), pl.col("temp").cast(pl.Float64)
    dp = p - p.shift(1).over(G)
    dt = (t - t.shift(1).over(G)).abs()
    rows = rows.with_columns(
        ((dp == 0) & (dt >= 0.01)).fill_null(False).alias("rep"),
        dt.alias("dt"),
        dp.alias("dp"),
    )
    return rows.group_by(G).agg(
        pl.len().alias("n"),
        (pl.col("rep").sum() / pl.len()).round(3).alias("rep_share"),
        pl.col("dt").filter(pl.col("rep")).median().round(3).alias("dT_med"),
        pl.col("dt").filter(pl.col("rep")).quantile(0.9).round(3).alias("dT_p90"),
        pl.col("dp").filter(pl.col("dp") > 0).median().round(3).alias("dp_med"),
        (pl.col("pres").max() - pl.col("pres").min()).round(1).alias("span"),
        pl.col("profile_timestamp").first().alias("ts"),
        pl.col("longitude").first().alias("lon"),
        pl.col("latitude").first().alias("lat"),
        pl.col("src_pass").unique().sort().str.join(",").alias("passes"),
        pl.col("direction").unique().sort().str.join(",").alias("dir"),
    )


def check(stem):
    marked = (
        pl.read_csv(f"report/clean/markpass/{stem}.profiles.tsv", separator="\t",
                    infer_schema_length=0)
        .filter((pl.col("cast_pass") == "mixed") & pl.col("mixed_by").str.contains("repeat"))
        .select(pl.col("platform_code"), pl.col("profile_no").cast(pl.UInt32), "mixed_by")
    )
    keys = pl.concat([
        marked.select(G),
        marked.select(pl.col("platform_code"), (pl.col("profile_no") - 1).alias("profile_no")),
    ]).unique()
    rows = (
        pl.scan_parquet(f"output/clean/filter/{stem}.parquet")
        .select(G + ["profile_timestamp", "longitude", "latitude", "pres", "temp", "src_pass",
                     "direction"])
        .with_columns(pl.col("profile_no").cast(pl.UInt32))
        .with_row_index("row")
        .join(keys.lazy(), on=G, how="semi")
        .filter(pl.col("pres").is_finite() & pl.col("temp").is_finite())
        .sort("row")
        .collect()
    )
    st = stats(rows)
    up = st.join(marked, on=G).filter(pl.col("passes") == "up")
    down = st.with_columns((pl.col("profile_no") + 1).alias("profile_no"))
    pairs = up.join(down, on=["platform_code", "profile_no", "ts", "lon", "lat"], how="left",
                    suffix="_down")
    has = pairs.filter(pl.col("n_down").is_not_null())
    print(f"\n===== {stem}: {up.height} separated upcast(s) marked by repeat;"
          f" {has.height} with their downcast just before them")
    print("By platform (medians; the downcast's after the slash):")
    print(
        has.group_by("platform_code")
        .agg(
            pl.len().alias("pairs"),
            pl.col("n").median().alias("n_up"),
            pl.col("n_down").median().alias("n_down"),
            pl.col("rep_share").median().alias("rep_up"),
            pl.col("rep_share_down").median().alias("rep_down"),
            ((pl.col("rep_share_down") >= 0.1) & (pl.col("rep_share_down") * pl.col("n_down") >= 5))
            .sum().alias("down_also_marked"),
            pl.col("dT_med").median().alias("dT_up"),
            pl.col("dT_med_down").median().alias("dT_down"),
            pl.col("dT_p90").median().alias("dT90_up"),
            pl.col("dT_p90_down").median().alias("dT90_down"),
            pl.col("dp_med").median().alias("dp_up"),
            pl.col("dp_med_down").median().alias("dp_down"),
            pl.col("span").median().alias("span_up"),
            pl.col("span_down").median().alias("span_down"),
            pl.col("dir").unique().sort().str.join("|").alias("dir_up"),
            pl.col("dir_down").unique().sort().str.join("|").alias("dir_down"),
        )
        .sort("pairs", descending=True)
    )
    if pairs.height > has.height:
        print("Without a downcast just before them, by platform:")
        print(pairs.filter(pl.col("n_down").is_null()).group_by("platform_code").len()
              .sort("len", descending=True))
    print("Examples:")
    print(
        has.sort("rep_share", descending=True)
        .select("platform_code", "profile_no", "ts", "n", "n_down", "rep_share", "rep_share_down",
                "dT_med", "dT_med_down", "dT_p90", "dT_p90_down", "dp_med", "dp_med_down",
                "span", "span_down")
        .head(12)
    )


for s in STEMS:
    check(s)
