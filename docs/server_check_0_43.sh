#!/usr/bin/env bash
#
# server_check_0_43.sh: rerun ctddump's chain with 0.43.1 (markpres keeps a
# cast stored again apart, markdup finds it and the same data under another
# code, dedup drops only duplicates by date and position and exact copies,
# markdup marks repeated levels, convert sets Sea-Bird's bad value missing,
# markpass writes the per-profile facts, every file is stamped) on all eight
# products, and print the tables for the report back to nrtqc-diff
# (docs/report_back_records.md, docs/report_back_dedup.md).
#
# Run from the pipeline root (where source/, output/ and report/ live), with
# ctddump 0.43.1 on PATH and its scripts in SCRIPTS. The run goes through every
# step: convert (from the NetCDF, or from the merge with -f merge), clean,
# dedup, compare and summary (the summary pages read compare's reports).
#
#   bash server_check_0_43.sh [-t THREADS] [-s SCRIPTS] [-f FROM] [-r RECORDS] [-l LABELS] [-c CORA_BO] [--skip-run]  2>&1 | tee check_0_43.log
#
# To run the pipeline scripts yourself instead:
#
#   bash server_check_0_43.sh --snapshot-only      # before the run, on the 0.42 outputs
#   (convert_data.sh, clean_data.sh, dedup_data.sh, compare_data.sh, summary_data.sh, ...)
#   bash server_check_0_43.sh --skip-run -r RECORDS -l LABELS 2>&1 | tee check_0_43.log
#
# -t THREADS   threads per ctddump call in convert (convert_data.sh -t;
#              default: 8). The products run in parallel on top of this.
# -s SCRIPTS   the 0.43.1 pipeline scripts
#              (default: /localscratch/takaya/workspace/ctddump/scripts)
# -f FROM      convert: from the NetCDF, `convert_data.sh all` (default)
#              merge: reuse the per-file Parquet, `convert_data.sh merge`
# -r RECORDS   nrtqc-diff's handoff_ctddump_records.tsv (optional)
# -l LABELS    nrtqc-diff's handoff_ctddump_review_labels.tsv (optional)
# -c CORA_BO   the Baltic CORA NetCDF (default:
#              source/INSITU_GLO_PHY_TS_DISCRETE_MY_013_001/cmems_obs-ins_glo_phy-temp-sal_my_cora_irr_202511/baltic)
# --snapshot-only  save the 0.42 profiles and reports (see below), then stop
# --skip-run   print the tables from an existing run
#
# Before the run, the 0.42 profiles of output/dedup/markdup are saved to
# check_0_43/prof42_<stem>.parquet, and report/clean/markpass, report/dedup and
# report/compare are copied to *_0_42 (once each; existing copies are kept).
# Needs python3 with polars. The Baltic metadata step needs netCDF4, in
# python3 or in the python named by NC_PY.

set -euo pipefail

SCRIPTS=/localscratch/takaya/workspace/ctddump/scripts
RECORDS=""
LABELS=""
CORA_BO=source/INSITU_GLO_PHY_TS_DISCRETE_MY_013_001/cmems_obs-ins_glo_phy-temp-sal_my_cora_irr_202511/baltic
THREADS=8
RUN=1
FROM=convert
while [[ $# -gt 0 ]]; do
  case "$1" in
    -t) THREADS="$2"; shift 2 ;;
    -s) SCRIPTS="$2"; shift 2 ;;
    -f) FROM="$2"; shift 2 ;;
    -r) RECORDS="$2"; shift 2 ;;
    -l) LABELS="$2"; shift 2 ;;
    -c) CORA_BO="$2"; shift 2 ;;
    --skip-run) RUN=0; shift ;;
    --snapshot-only) RUN=snapshot; shift ;;
    *) echo "Unknown option: $1" >&2; exit 1 ;;
  esac
done

case "$FROM" in convert) CONVERT=all ;; merge) CONVERT=merge ;; *) echo "-f takes convert or merge, not: $FROM" >&2; exit 1 ;; esac

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
STEMS="nrt_ar_ar nrt_ar_gl cora_ar nrt_bo_bo cora_bo nrt_mo_mo nrt_mo_gl cora_mo"
CHECK=check_0_43
mkdir -p "$CHECK"
ctddump --version
python3 -c "import polars" || { echo "python3 has no polars." >&2; exit 1; }

# The 0.42 profiles and reports, before the run overwrites them. A markdup
# output that already has 0.43 columns (dup_reason) is not saved as 0.42.
snapshot() {
  # The 0.42 profiles, before the run overwrites them.
  for s in $STEMS; do
    f=output/dedup/markdup/$s.parquet
    [[ -f "$CHECK/prof42_$s.parquet" || ! -f "$f" ]] && continue
    if python3 -c "import sys, polars as pl; sys.exit('dup_reason' not in pl.scan_parquet(sys.argv[1]).collect_schema().names())" "$f"; then
      echo "not saving $f: it is already a 0.43 output"
      continue
    fi
    echo "saving the 0.42 profiles of $s"
    python3 - "$f" "$CHECK/prof42_$s.parquet" <<'EOF'
import sys, polars as pl
(pl.scan_parquet(sys.argv[1]).group_by('platform_code', 'profile_no')
 .agg(pl.col('cast_pass').first(), pl.col('mixed_by').first(), pl.col('is_dup').first(), pl.len().alias('n_obs'))
 .collect(engine='streaming').write_parquet(sys.argv[2]))
EOF
  done
  for d in report/clean/markpass report/dedup report/compare; do
    [[ -d "$d" && ! -d "${d}_0_42" ]] && cp -r "$d" "${d}_0_42"
  done
}

if [[ "$RUN" == snapshot ]]; then
  snapshot
  echo "Saved in $CHECK/ and report/*_0_42. Now run the pipeline, then this script with --skip-run."
  exit 0
fi

if [[ "$RUN" == 1 ]]; then
  if ! ctddump report bad-values --help >/dev/null 2>&1; then
    echo "ctddump on PATH ($(command -v ctddump)) has no report bad-values: install 0.43.1 first." >&2
    exit 1
  fi
  for f in convert_data.sh clean_data.sh dedup_data.sh compare_data.sh summary_data.sh; do
    [[ -x "$SCRIPTS/$f" ]] || { echo "Not found or not executable: $SCRIPTS/$f" >&2; exit 1; }
  done
  snapshot
  echo "convert: $THREADS threads per ctddump call"
  "$SCRIPTS/convert_data.sh" -y -t "$THREADS" "$CONVERT"
  "$SCRIPTS/clean_data.sh" -y all
  "$SCRIPTS/dedup_data.sh" -y all
  "$SCRIPTS/compare_data.sh" -y all
  "$SCRIPTS/summary_data.sh" -y
fi

# The value of column <name> in a one-row TSV, or the sum over its rows.
col_sum() {  # <file> <name>
  [[ -f "$1" ]] || { echo "-"; return; }
  awk -F'\t' -v c="$2" 'NR==1 {for (i=1;i<=NF;i++) if ($i==c) k=i; next} k {s+=$k} END {print (k ? s+0 : "-")}' "$1"
}

echo
echo "== Records kept apart by markpres (report/convert/upcast/<stem>.records.tsv: records by case)"
printf '%-10s %10s %10s %10s\n' stem split kept_joined parts_gt0
for s in $STEMS; do
  f=report/convert/upcast/$s.records.tsv
  [[ -f "$f" ]] || { echo "$s: no $f"; continue; }
  awk -F'\t' -v s="$s" 'NR==1 {for (i=1;i<=NF;i++) c[$i]=i; next}
    {n[$c["case"]]++; if ($c["part"]>0) p++}
    END {printf "%-10s %10d %10d %10d\n", s, n["split"], n["kept_joined"], p}' "$f"
done

echo
echo "== Marks in the cleaned data (markpass), 0.42 and 0.43"
printf '%-10s %10s %10s %8s %8s %8s %8s %8s %8s %8s\n' stem prof042 prof043 mixed042 mixed043 stored repeat zigzag branches dense
for s in $STEMS; do
  o=report/clean/markpass_0_42/$s.summary.tsv; f=report/clean/markpass/$s.summary.tsv
  printf '%-10s %10s %10s %8s %8s %8s %8s %8s %8s %8s\n' "$s" \
    "$(col_sum "$o" n_profiles)" "$(col_sum "$f" n_profiles)" "$(col_sum "$o" n_mixed)" "$(col_sum "$f" n_mixed)" \
    "$(col_sum "$f" n_stored)" "$(col_sum "$f" n_repeat)" "$(col_sum "$f" n_zigzag)" \
    "$(col_sum "$f" n_branches)" "$(col_sum "$f" n_dense)"
done

echo
echo "== Profiles and observations by stage, 0.42 and 0.43 (platform reports)"
printf '%-10s %12s %12s %12s %12s %10s %10s\n' stem dedup_042 dedup_043 dedup_obs042 dedup_obs043 mixed042 mixed043
for s in $STEMS; do
  o=report/dedup_0_42/dedup/$s.parquet.tsv; c=report/dedup/dedup/$s.parquet.tsv
  printf '%-10s %12s %12s %12s %12s %10s %10s\n' "$s" \
    "$(col_sum "$o" n_profiles)" "$(col_sum "$c" n_profiles)" "$(col_sum "$o" n_obs)" "$(col_sum "$c" n_obs)" \
    "$(col_sum "$o" mixed_profiles)" "$(col_sum "$c" mixed_profiles)"
done

echo
echo "== Product comparisons (compare_data.sh), 0.42 then 0.43"
for f in report/compare/*.tsv; do
  [[ -f "$f" ]] || { echo "no report/compare/*.tsv"; break; }
  echo "-- ${f##*/}"
  o=report/compare_0_42/${f##*/}
  if [[ -f "$o" ]]; then echo "0.42:"; column -t -s $'\t' "$o"; fi
  echo "0.43:"; column -t -s $'\t' "$f"
done

args=("$CHECK")
[[ -n "$RECORDS" ]] && args+=(-r "$RECORDS")
[[ -n "$LABELS" ]] && args+=(-l "$LABELS")
python3 "$HERE/server_check_0_43.py" "${args[@]}"

# Request 3: the Baltic CORA code pairs found by values, against the metadata
# each profile carries in the source NetCDF.
echo
echo "== Baltic CORA values pairs across codes: the source metadata of both profiles"
NC_PY=${NC_PY:-python3}
if "$NC_PY" -c "import netCDF4" 2>/dev/null && [[ -f output/dedup/markdup/cora_bo.pairs.tsv && -d "$CORA_BO" ]]; then
  "$NC_PY" "$HERE/server_check_0_43_baltic.py" output/dedup/markdup/cora_bo.pairs.tsv "$CORA_BO" "$CHECK/baltic_meta.tsv"
else
  echo "skipped: needs $NC_PY with netCDF4 (set NC_PY), output/dedup/markdup/cora_bo.pairs.tsv and $CORA_BO"
fi

# Request 5: Sea-Bird's bad value (-9.99e-29) stored as data.
echo
echo "== Sea-Bird's bad value: levels and profiles per product (report/convert/<stem>.bad_values.tsv)"
printf '%-10s %-8s %10s %10s\n' stem variable levels profiles*
echo '   (*summed over input flags: a profile with two flags counts twice)'
for s in $STEMS; do
  f=report/convert/$s.bad_values.tsv
  [[ -f "$f" ]] || { echo "$s: no $f"; continue; }
  awk -F'\t' -v s="$s" 'NR>1 {n[$2]+=$5; p[$2]+=$6} END {for (v in n) printf "%-10s %-8s %10d %10d\n", s, v, n[v], p[v]}' "$f" | sort
done
echo "   per platform and input flag:"
for s in $STEMS; do
  f=report/convert/$s.bad_values.tsv
  [[ -f "$f" ]] && awk -F'\t' -v s="$s" 'NR>1 {print s "\t" $0}' "$f"
done | column -t -s $'\t'
