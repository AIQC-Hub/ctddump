#!/usr/bin/env bash
#
# server_check_0_42.sh: rerun ctddump's whole chain with 0.42 (convert writes
# null for a missing direction variable; markpass has tests 4 and 5, the
# severity columns, and keeps the source columns) on all eight products, and
# print the counts for the report back to nrtqc-diff
# (docs/report_back_missed_merges.md).
#
# Run from the pipeline root (where source/, output/ and report/ live), with
# ctddump 0.42 on PATH and its scripts in SCRIPTS. The source files are those
# of the 0.41 run, so the profile numbers should stay those of 0.41 (and of
# the labels file): the script checks the profile counts against 0.41.
#
#   bash server_check_0_42.sh [-s SCRIPTS] [-l LABELS] [--skip-run]  2>&1 | tee check_0_42.log
#
# -s SCRIPTS   the 0.42 pipeline scripts
#              (default: /localscratch/takaya/workspace/ctddump/scripts)
# -l LABELS    nrtqc-diff's handoff_ctddump_review_labels.tsv (optional: the
#              labelled profiles are scored when given)
# --skip-run   print the counts from an existing run
# --no-convert reuse the merged files (the direction nulls then do not appear:
#              every missing variable still reads as a fill cell)
#
# The 0.41 marks are kept for the comparison: before the run, report/clean/markpass
# is copied to report/clean/markpass_0_41 (once; an existing copy is kept).

set -euo pipefail

SCRIPTS=/localscratch/takaya/workspace/ctddump/scripts
LABELS=""
RUN=1
CONVERT=1
while [[ $# -gt 0 ]]; do
  case "$1" in
    -s) SCRIPTS="$2"; shift 2 ;;
    -l) LABELS="$2"; shift 2 ;;
    --skip-run) RUN=0; shift ;;
    --no-convert) CONVERT=0; shift ;;
    *) echo "Unknown option: $1" >&2; exit 1 ;;
  esac
done

STEMS="nrt_ar_ar nrt_ar_gl cora_ar nrt_bo_bo cora_bo nrt_mo_mo nrt_mo_gl cora_mo"
OLD=report/clean/markpass_0_41
NEW=report/clean/markpass
ctddump --version

if [[ "$RUN" == 1 ]]; then
  if ! ctddump markpass --help 2>/dev/null | grep -q -- --branches-min-sep; then
    echo "ctddump on PATH ($(command -v ctddump)) has no --branches-min-sep: install 0.42 first." >&2
    exit 1
  fi
  for f in convert_data.sh clean_data.sh dedup_data.sh summary_data.sh; do
    [[ -x "$SCRIPTS/$f" ]] || { echo "Not found or not executable: $SCRIPTS/$f" >&2; exit 1; }
  done
  if [[ ! -d "$OLD" ]]; then
    [[ -d "$NEW" ]] || { echo "No $NEW to keep as the 0.41 marks." >&2; exit 1; }
    cp -r "$NEW" "$OLD"
  fi
  if [[ "$CONVERT" == 1 ]]; then
    "$SCRIPTS/convert_data.sh" -y all
  fi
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
printf '%-10s %10s %10s %7s %7s %7s %7s %7s %8s %7s\n' stem profiles down up mixed stored repeat zigzag branches dense
for s in $STEMS; do
  f=$NEW/$s.summary.tsv
  printf '%-10s %10s %10s %7s %7s %7s %7s %7s %8s %7s\n' "$s" \
    "$(col_sum "$f" n_profiles)" "$(col_sum "$f" n_down)" "$(col_sum "$f" n_up)" "$(col_sum "$f" n_mixed)" \
    "$(col_sum "$f" n_stored)" "$(col_sum "$f" n_repeat)" "$(col_sum "$f" n_zigzag)" \
    "$(col_sum "$f" n_branches)" "$(col_sum "$f" n_dense)"
done

echo
echo "== Profiles in the cleaned data, 0.41 and 0.42 (must be equal for the comparisons below)"
printf '%-10s %10s %10s\n' stem n041 n042
for s in $STEMS; do
  printf '%-10s %10s %10s\n' "$s" "$(col_sum "$OLD/$s.summary.tsv" n_profiles)" "$(col_sum "$NEW/$s.summary.tsv" n_profiles)"
done

echo
echo "== Passes the direction marks do not describe (markpass, cleaned data)"
printf '%-10s %7s %7s | %7s %7s %7s %7s %7s | %7s %7s %7s\n' stem error warning no_var fill unknown one_mark several w_sev w_order w_up_unm
for s in $STEMS; do
  f=$NEW/$s.summary.tsv
  printf '%-10s %7s %7s | %7s %7s %7s %7s %7s | %7s %7s %7s\n' "$s" \
    "$(col_sum "$f" n_error)" "$(col_sum "$f" n_warning)" "$(col_sum "$f" n_error_no_variable)" "$(col_sum "$f" n_error_fill)" \
    "$(col_sum "$f" n_error_unknown)" "$(col_sum "$f" n_error_one_mark)" "$(col_sum "$f" n_error_several_marks)" \
    "$(col_sum "$f" n_warning_several_marks)" "$(col_sum "$f" n_warning_against_order)" "$(col_sum "$f" n_warning_up_unmarked)"
done
echo "   platforms:"
printf '%-10s %7s %7s | %7s %7s %7s %7s %7s | %7s %7s %7s\n' stem error warning no_var fill unknown one_mark several w_sev w_order w_up_unm
for s in $STEMS; do
  f=$NEW/$s.summary.tsv
  printf '%-10s %7s %7s | %7s %7s %7s %7s %7s | %7s %7s %7s\n' "$s" \
    "$(col_sum "$f" platforms_error)" "$(col_sum "$f" platforms_warning)" "$(col_sum "$f" platforms_error_no_variable)" \
    "$(col_sum "$f" platforms_error_fill)" "$(col_sum "$f" platforms_error_unknown)" "$(col_sum "$f" platforms_error_one_mark)" \
    "$(col_sum "$f" platforms_error_several_marks)" "$(col_sum "$f" platforms_warning_several_marks)" \
    "$(col_sum "$f" platforms_warning_against_order)" "$(col_sum "$f" platforms_warning_up_unmarked)"
done
echo "   after de-duplication (report/dedup/dedup):"
printf '%-10s %10s %10s %10s\n' stem profiles error warning
for s in $STEMS; do
  c=report/dedup/dedup/$s.parquet.tsv
  printf '%-10s %10s %10s %10s\n' "$s" "$(col_sum "$c" n_profiles)" "$(col_sum "$c" error_profiles)" "$(col_sum "$c" warning_profiles)"
done

echo
echo "== Source files and records by direction mark (markpres, whole files)"
printf '%-10s %7s %7s %7s %10s %10s %10s %10s %10s %10s\n' stem files with without records A D U fill none
for s in $STEMS; do
  f=report/convert/upcast/$s.direction_files.tsv
  [[ -f "$f" ]] || { echo "$s: no $f"; continue; }
  awk -F'\t' -v s="$s" 'NR==1 {for (i=1;i<=NF;i++) c[$i]=i; next}
    {all[$c["filename"]]=1; if ($c["direction_variable"]=="yes") w[$c["filename"]]=1
     n+=$c["n_records"]; a+=$c["n_a"]; d+=$c["n_d"]; u+=$c["n_u"]; fl+=$c["n_fill"]; no+=$c["n_none"]}
    END {for (k in all) na++; for (k in w) nw++;
      printf "%-10s %7d %7d %7d %10d %10d %10d %10d %10d %10d\n", s, na, nw, na-nw, n, a, d, u, fl, no}' "$f"
done

echo
echo "== Moves from 0.41 (same profile numbers)"
echo "   down_to_mixed by the new tests: branches (alone or with dense), dense alone; mixed_to_down; up_to_mixed"
printf '%-10s %8s %8s %8s %8s %8s %8s\n' stem mixed041 mixed042 to_mixed branches dense_only to_down
for s in $STEMS; do
  o=$OLD/$s.profiles.tsv; n=$NEW/$s.profiles.tsv
  [[ -f "$o" && -f "$n" ]] || continue
  awk -F'\t' -v s="$s" '
    FNR==1 {for (i=1;i<=NF;i++) h[i]=$i; for (i=1;i<=NF;i++) c[$i]=i; next}
    FILENAME==ARGV[1] {old[$c["platform_code"] SUBSEP $c["profile_no"]]=$c["cast_pass"]; next}
    {new[$c["platform_code"] SUBSEP $c["profile_no"]]=$c["cast_pass"]; by[$c["platform_code"] SUBSEP $c["profile_no"]]=$c["mixed_by"]}
    END {
      for (k in old) if (old[k]=="mixed") {mo++; if (new[k]!="mixed") down++}
      for (k in new) if (new[k]=="mixed") {mn++; if (old[k]!="mixed") {tm++; if (by[k] ~ /branches/) br++; else if (by[k] ~ /dense/) de++}}
      printf "%-10s %8d %8d %8d %8d %8d %8d\n", s, mo, mn, tm, br, de, down
    }' "$o" "$n"
done

echo
echo "== Mixed profiles by test combination (markpass profiles TSV)"
for s in $STEMS; do
  f=$NEW/$s.profiles.tsv
  [[ -f "$f" ]] || continue
  awk -F'\t' -v s="$s" 'NR==1 {for (i=1;i<=NF;i++) {if ($i=="cast_pass") p=i; if ($i=="mixed_by") m=i}; next}
    $p=="mixed" {n[$m]++} END {for (k in n) printf "%-10s %-30s %8d\n", s, k, n[k]}' "$f" | sort
done

echo
echo "== Profiles and observations by stage (platform reports)"
printf '%-10s %12s %14s %12s %14s %10s %10s\n' stem clean_prof clean_obs dedup_prof dedup_obs dedup_up dedup_mixed
for s in $STEMS; do
  b=report/clean/dropna/$s.parquet.tsv
  c=report/dedup/dedup/$s.parquet.tsv
  printf '%-10s %12s %14s %12s %14s %10s %10s\n' "$s" \
    "$(col_sum "$b" n_profiles)" "$(col_sum "$b" n_obs)" \
    "$(col_sum "$c" n_profiles)" "$(col_sum "$c" n_obs)" "$(col_sum "$c" up_profiles)" "$(col_sum "$c" mixed_profiles)"
done

if [[ -n "$LABELS" && -f "$LABELS" ]]; then
  echo
  echo "== Labelled profiles (label, then 0.41 and 0.42 marks)"
  for s in $STEMS; do
    o=$OLD/$s.profiles.tsv; n=$NEW/$s.profiles.tsv
    [[ -f "$n" ]] || continue
    awk -F'\t' -v s="$s" '
      FNR==1 {delete c; for (i=1;i<=NF;i++) c[$i]=i; f++; next}
      f==1 {if ($c["ctddump_stem"]==s) {lab[$c["platform_code"] SUBSEP $c["profile_no"]]=$c["label"]; id[$c["platform_code"] SUBSEP $c["profile_no"]]=$c["id"]}; next}
      f==2 {ob[$c["platform_code"] SUBSEP $c["profile_no"]]=$c["mixed_by"]; op[$c["platform_code"] SUBSEP $c["profile_no"]]=$c["cast_pass"]; next}
      f==3 {nb[$c["platform_code"] SUBSEP $c["profile_no"]]=$c["mixed_by"]; np[$c["platform_code"] SUBSEP $c["profile_no"]]=$c["cast_pass"]; next}
      END {for (k in lab) {split(k, a, SUBSEP);
        printf "%s\t%s\t%s\t%s\t%s\t%s:%s\t%s:%s\n", lab[k], id[k], s, a[1], a[2],
          (k in op ? op[k] : "down"), ob[k], (k in np ? np[k] : "down"), nb[k]}}' "$LABELS" "${o:-/dev/null}" "$n"
  done | sort -k1,1 -k2,2n
  echo
  echo "== Labelled profiles marked mixed in 0.42, by label"
  for s in $STEMS; do
    n=$NEW/$s.profiles.tsv
    [[ -f "$n" ]] || continue
    awk -F'\t' -v s="$s" 'FNR==1 {delete c; for (i=1;i<=NF;i++) c[$i]=i; f++; next}
      f==1 {if ($c["ctddump_stem"]==s) lab[$c["platform_code"] SUBSEP $c["profile_no"]]=$c["label"]; next}
      $c["cast_pass"]=="mixed" && (($c["platform_code"] SUBSEP $c["profile_no"]) in lab) {print lab[$c["platform_code"] SUBSEP $c["profile_no"]]}' "$LABELS" "$n"
  done | sort | uniq -c
  awk -F'\t' 'NR>1 {n[$9]++} END {for (k in n) printf "  of %s: %d\n", k, n[k]}' "$LABELS" | sort
fi

echo
echo "== 58GD:5029 (Baltic CORA, marked stored in 0.41): its levels in stored order"
f=output/clean/markpass/cora_bo.parquet
if [[ -f "$f" ]] && python3 -c "import polars" 2>/dev/null; then
  python3 - "$f" <<'EOF'
import sys, polars as pl
d = (pl.scan_parquet(sys.argv[1])
     .filter((pl.col("platform_code") == "58GD") & (pl.col("profile_no") == 5029))
     .select("filename", "src_profile_no", "src_observation_no", "pres", "temp", "psal", "cast_pass", "mixed_by")
     .sort("filename", "src_profile_no", "src_observation_no").collect())
with pl.Config(tbl_rows=200):
    print(d)
EOF
else
  echo "(needs $f and python3 with polars)"
fi
