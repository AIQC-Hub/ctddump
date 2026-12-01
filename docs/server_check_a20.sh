#!/usr/bin/env bash
#
# server_check_a20.sh: rerun ctddump's pipeline with the mixed-passes build
# (feature/mixed-passes, A20) on all eight products, and print the counts for
# the report back to nrtqc-diff.
#
# Run from the pipeline root (where source/, output/ and report/ live), with the
# branch's ctddump on PATH and the branch's scripts in SCRIPTS. The per-file
# Parquet that 0.40 converted is reused: only markpres, the merge, the cleaning
# and the de-duplication run again.
#
#   bash server_check_a20.sh [-t THREADS] [-s SCRIPTS] [--skip-run]  2>&1 | tee a20_check.log
#
# -t THREADS   threads for markpres and the merge (default: 8)
# -s SCRIPTS   the branch's pipeline scripts
#              (default: /localscratch/takaya/workspace/ctddump/scripts)
# --skip-run   print the counts from an existing run

set -euo pipefail

THREADS=8
SCRIPTS=/localscratch/takaya/workspace/ctddump/scripts
RUN=1
while [[ $# -gt 0 ]]; do
  case "$1" in
    -t) THREADS="$2"; shift 2 ;;
    -s) SCRIPTS="$2"; shift 2 ;;
    --skip-run) RUN=0; shift ;;
    *) echo "Unknown option: $1" >&2; exit 1 ;;
  esac
done

STEMS="nrt_ar_ar nrt_ar_gl cora_ar nrt_bo_bo cora_bo nrt_mo_mo nrt_mo_gl cora_mo"
ctddump --version

if [[ "$RUN" == 1 ]]; then
  # The branch reports the same version as 0.40, so check for its new command
  # before anything is removed.
  if ! ctddump markpass --help >/dev/null 2>&1; then
    echo "ctddump on PATH ($(command -v ctddump)) has no markpass command: build feature/mixed-passes first." >&2
    exit 1
  fi
  for f in convert_data.sh clean_data.sh dedup_data.sh summary_data.sh; do
    [[ -x "$SCRIPTS/$f" ]] || { echo "Not found or not executable: $SCRIPTS/$f" >&2; exit 1; }
  done
  if ! grep -q markpass "$SCRIPTS/clean_data.sh"; then
    echo "$SCRIPTS/clean_data.sh has no markpass stage: check out feature/mixed-passes there." >&2
    exit 1
  fi
  # The 0.40 cleaning stage is clean/droppres; remove it so the summary pages
  # read the new clean/markpass only.
  rm -rf output/clean/droppres report/clean/droppres
  "$SCRIPTS/convert_data.sh" -y -t "$THREADS" merge
  "$SCRIPTS/convert_data.sh" -y -t "$THREADS" report
  "$SCRIPTS/clean_data.sh" -y all
  "$SCRIPTS/dedup_data.sh" -y all
  "$SCRIPTS/summary_data.sh" -y
fi

# The value of column <name> in a one-row TSV, or the sum over its rows.
col_sum() {  # <file> <name>
  [[ -f "$1" ]] || { echo "-"; return; }
  awk -F'\t' -v c="$2" 'NR==1 {for (i=1;i<=NF;i++) if ($i==c) k=i; next} k {s+=$k} END {print (k ? s+0 : "-")}' "$1"
}

echo
echo "== Marks in the cleaned data (markpass, in the region box after QC)"
printf '%-10s %10s %10s %8s %8s %8s %8s %8s\n' stem profiles down up mixed stored repeat zigzag
for s in $STEMS; do
  f=report/clean/markpass/$s.summary.tsv
  printf '%-10s %10s %10s %8s %8s %8s %8s %8s\n' "$s" \
    "$(col_sum "$f" n_profiles)" "$(col_sum "$f" n_down)" "$(col_sum "$f" n_up)" "$(col_sum "$f" n_mixed)" \
    "$(col_sum "$f" n_stored)" "$(col_sum "$f" n_repeat)" "$(col_sum "$f" n_zigzag)"
done

echo
echo "== Mixed profiles by test combination (markpass profiles TSV)"
for s in $STEMS; do
  f=report/clean/markpass/$s.profiles.tsv
  [[ -f "$f" ]] || continue
  awk -F'\t' -v s="$s" 'NR==1 {for (i=1;i<=NF;i++) {if ($i=="cast_pass") p=i; if ($i=="mixed_by") m=i}; next}
    $p=="mixed" {n[$m]++} END {for (k in n) printf "%-10s %-22s %8d\n", s, k, n[k]}' "$f" | sort
done

echo
echo "== Full casts in the cleaned data (markpass --report)"
printf '%-10s %8s %8s %8s %8s %8s %10s %12s\n' stem one_rec split by_mark up_only whole up_records up_levels
for s in $STEMS; do
  f=report/clean/markpass/$s.casts.summary.tsv
  printf '%-10s %8s %8s %8s %8s %8s %10s %12s\n' "$s" \
    "$(col_sum "$f" n_one_record)" "$(col_sum "$f" n_split_records)" "$(col_sum "$f" n_split_by_mark)" \
    "$(col_sum "$f" n_up_only)" "$(col_sum "$f" n_kept_whole)" "$(col_sum "$f" n_records_dropped)" \
    "$(col_sum "$f" n_levels_dropped)"
done

echo
echo "== Records with two or more passes in their stored order (markpres, whole files)"
for s in $STEMS; do
  f=report/convert/upcast/$s.passes.tsv
  [[ -f "$f" ]] || continue
  printf '%-10s %8d\n' "$s" "$(($(wc -l < "$f") - 1))"
done

echo
echo "== Profiles and observations by stage (platform reports)"
printf '%-10s %12s %14s %12s %14s %12s %14s %10s %10s\n' stem filter_prof filter_obs clean_prof clean_obs dedup_prof dedup_obs dedup_up dedup_mixed
for s in $STEMS; do
  a=report/clean/filter/$s.parquet.tsv
  b=report/clean/dropna/$s.parquet.tsv
  c=report/dedup/dedup/$s.parquet.tsv
  printf '%-10s %12s %14s %12s %14s %12s %14s %10s %10s\n' "$s" \
    "$(col_sum "$a" n_profiles)" "$(col_sum "$a" n_obs)" "$(col_sum "$b" n_profiles)" "$(col_sum "$b" n_obs)" \
    "$(col_sum "$c" n_profiles)" "$(col_sum "$c" n_obs)" "$(col_sum "$c" up_profiles)" "$(col_sum "$c" mixed_profiles)"
done

echo
echo "== Named cases (markpass profiles TSV; profile_no is the new merge's)"
for pair in nrt_ar_ar:LCLJ nrt_ar_ar:3YAR nrt_ar_gl:LMBG nrt_mo_gl:EGES; do
  s=${pair%%:*}; p=${pair#*:}
  f=report/clean/markpass/$s.profiles.tsv
  [[ -f "$f" ]] || continue
  awk -F'\t' -v p="$p" -v s="$s" 'NR==1 {for (i=1;i<=NF;i++) h[$i]=i; next}
    $h["platform_code"]==p && $h["cast_pass"]=="mixed" {printf "%-10s %-6s %6s %-20s %-22s run T %s S %s\n", s, p, $h["profile_no"], $h["profile_timestamp"], $h["mixed_by"], $h["zigzag_temp_run"], $h["zigzag_psal_run"]}' "$f"
done
