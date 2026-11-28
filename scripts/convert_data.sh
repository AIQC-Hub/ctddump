#!/usr/bin/env bash
#
# convert_data.sh: convert the CTD source NetCDF (fetched by download_data.sh)
# to Parquet (data) and YAML (metadata) with ctddump, for the Arctic, Baltic,
# and Mediterranean seas: batch-convert, merge, export + merge headers, and
# summarise.
#
# Usage:
#   scripts/convert_data.sh [options] [command] [region ...]
#
# Commands:
#   process     Convert + merge Parquet, export + merge headers.
#   report      Summarise the merged Parquet/YAML outputs as TSV, and check the
#               pressure order of the per-file Parquet (ctddump checkpres).
#   all         process, then report.  (default)
#   merge       Only merge the per-file Parquet that `process` already wrote
#               (no NetCDF conversion, no headers), with the upcast reports.
#               Use it after updating ctddump, e.g. before `sweep`.
#   sweep       Optional, and not part of `all`: only needed to choose the upcast
#               thresholds. Decides the upcasts again at the defaults and with one
#               setting changed at a time (--min-upcast-levels, --min-upcast-rise,
#               --min-upcast-dbar) and writes the upcast reports of each setting
#               to $REPORT/convert/upcast/sweep/L<levels>_R<rise>_D<dbar>/. It
#               reads the measures the merge of `process` wrote
#               ($REPORT/convert/upcast/<stem>.measures.tsv, ctddump 0.38 or
#               later) with `ctddump concat upcast-recount`, so it takes seconds.
#               With --full-sweep it merges the per-file Parquet again for each
#               setting instead (the merged Parquet is discarded).
#               WARNING: a full sweep is a full merge per setting (7 per product
#               with the default values), so it takes hours, and can take days
#               for the large products (Mediterranean GL and CORA).
#   help        Show this help.
#
# Regions:  arctic  baltic  mediterranean   (default: all three; "all" also works)
#
# Options (may appear anywhere on the command line):
#   -t, --threads N   worker threads for ctddump           (default: 2)
#   -s, --src DIR     root of the downloaded NetCDF tree   (default: source)
#   -o, --out DIR     root for the generated data outputs  (default: output)
#   -r, --report DIR  root for the summary reports         (default: report)
#   --chunk-rows N    streaming chunk size in rows for ctddump; lower uses less
#                     memory but writes more Parquet row groups. Exported as
#                     CTDDUMP_CHUNK_ROWS   (default: ctddump's built-in 1,000,000)
#   --by-region     Parallelise per region instead of per unit (coarser: one
#                   worker per region, its three products processed in order).
#   --sequential    Process everything one unit at a time (no parallelism).
#   --time            Measure each ctddump step with GNU time and log its wall
#                     clock and peak memory. Off by default; needs the `time`
#                     package (not the shell builtin). Peak RSS is per process;
#                     for meaningful wall times pair it with --sequential.
#   --time-log FILE   Write the --time measurements to FILE (implies --time),
#                     so the screen keeps only the normal progress output.
#   --sweep-levels "N ..."  levels tried by `sweep`        (default: "3 5 10")
#   --sweep-rises "F ..."   rises tried by `sweep`         (default: "0.3 0.5 0.8")
#   --sweep-dbars "F ..."   floors (dbar) tried by `sweep` (default: "2 5 10")
#   --full-sweep      `sweep` merges again for each setting instead of reading
#                     the merge's measures. Slow: hours, or days (see above).
#   -y, --yes         Skip the confirmation prompt and start immediately.
#   -h, --help        Show this help.
#
# By default each (region, product) unit (the regional NRT, the Global (GL), and
# the CORA product of every selected region) runs in parallel, one worker per
# unit. Each ctddump call within a unit still uses -t/--threads worker threads.
#
# Requires: ctddump on PATH, and the source NetCDF in <src> (see download_data.sh).

set -euo pipefail

usage() { awk 'NR<3 {next} /^#/ {sub(/^# ?/, ""); print; next} {exit}' "$0"; }

# ---- Configuration (defaults; override with the options below) -----------
THREADS=2
SRC=source
OUT=output
REPORT=report
CHUNK_ROWS=      # empty → ctddump's built-in default (see CTDDUMP_CHUNK_ROWS)
ASSUME_YES=0
FULL_SWEEP=0    # 1 -> sweep re-merges for each setting (--full-sweep)
PARALLEL=unit   # unit | region | none
TIMING=0        # 1 → wrap each ctddump step in GNU time (--time)
TIME_LOG=       # non-empty → write timing lines here, not to stderr (--time-log)
SWEEP_LEVELS="3 5 10"      # sweep: --min-upcast-levels values
SWEEP_RISES="0.3 0.5 0.8"  # sweep: --min-upcast-rise values
SWEEP_DBARS="2 5 10"       # sweep: --min-upcast-dbar values
# The defaults the sweep holds fixed while it changes one setting (ctddump's own).
SWEEP_DEFAULT_LEVELS=5 SWEEP_DEFAULT_RISE=0.5 SWEEP_DEFAULT_DBAR=5

# ---- Parse options -------------------------------------------------------
# Options may appear anywhere; the remaining words are the command and regions.
ARGS=()
while [[ $# -gt 0 ]]; do
  case "$1" in
    -t|--threads) THREADS="${2:?--threads requires a value}"; shift 2 ;;
    --threads=*)  THREADS="${1#*=}"; shift ;;
    -s|--src)     SRC="${2:?--src requires a directory}"; shift 2 ;;
    --src=*)      SRC="${1#*=}"; shift ;;
    -o|--out)     OUT="${2:?--out requires a directory}"; shift 2 ;;
    --out=*)      OUT="${1#*=}"; shift ;;
    -r|--report)  REPORT="${2:?--report requires a directory}"; shift 2 ;;
    --report=*)   REPORT="${1#*=}"; shift ;;
    --chunk-rows) CHUNK_ROWS="${2:?--chunk-rows requires a value}"; shift 2 ;;
    --chunk-rows=*) CHUNK_ROWS="${1#*=}"; shift ;;
    --by-region)  PARALLEL=region; shift ;;
    --sequential) PARALLEL=none; shift ;;
    --time)       TIMING=1; shift ;;
    --time-log)   TIME_LOG="${2:?--time-log requires a file}"; TIMING=1; shift 2 ;;
    --time-log=*) TIME_LOG="${1#*=}"; TIMING=1; shift ;;
    --sweep-levels) SWEEP_LEVELS="${2:?--sweep-levels requires a value}"; shift 2 ;;
    --sweep-levels=*) SWEEP_LEVELS="${1#*=}"; shift ;;
    --sweep-rises) SWEEP_RISES="${2:?--sweep-rises requires a value}"; shift 2 ;;
    --sweep-rises=*) SWEEP_RISES="${1#*=}"; shift ;;
    --sweep-dbars) SWEEP_DBARS="${2:?--sweep-dbars requires a value}"; shift 2 ;;
    --sweep-dbars=*) SWEEP_DBARS="${1#*=}"; shift ;;
    -y|--yes)     ASSUME_YES=1; shift ;;
    --full-sweep) FULL_SWEEP=1; shift ;;
    -h|--help)    usage; exit 0 ;;
    --)           shift; ARGS+=("$@"); break ;;
    -*)           echo "Unknown option: $1" >&2; usage; exit 1 ;;
    *)            ARGS+=("$1"); shift ;;
  esac
done

# A --chunk-rows value is passed to every ctddump child process via the env var
# it reads (CTDDUMP_CHUNK_ROWS); leaving it unset keeps ctddump's built-in default.
[[ -n "$CHUNK_ROWS" ]] && export CTDDUMP_CHUNK_ROWS="$CHUNK_ROWS"

# --time measures each ctddump step with GNU time (wall clock + peak RSS). Resolve
# a GNU-compatible `time` binary (the shell builtin cannot report memory) and
# verify it supports -f up front, so the run fails fast with an install hint rather
# than mid-pipeline. Override the binary with CTDDUMP_TIME_BIN if needed.
TIME_BIN="${CTDDUMP_TIME_BIN:-}"
if [[ "$TIMING" == 1 ]]; then
  if [[ -z "$TIME_BIN" ]]; then
    if [[ -x /usr/bin/time ]]; then
      TIME_BIN=/usr/bin/time
    elif command -v gtime >/dev/null 2>&1; then
      TIME_BIN=$(command -v gtime)
    fi
  fi
  # Probe with -o so we confirm time actually wraps the command and writes stats
  # (a binary that merely ignores -f, or one like /bin/true that swallows every
  # argument, would pass a bare exit-status check yet capture nothing).
  probe=$(mktemp)
  if [[ -z "$TIME_BIN" ]] || ! "$TIME_BIN" -o "$probe" -f '%e' true 2>/dev/null || [[ ! -s "$probe" ]]; then
    rm -f "$probe"
    echo "Error: --time needs GNU time (the 'time' package), not the shell builtin." >&2
    echo "       Install it (e.g. sudo apt-get install time) or set CTDDUMP_TIME_BIN." >&2
    exit 1
  fi
  rm -f "$probe"
fi

# --time-log routes the timing lines to a file (and implies --time). Create it
# fresh up front so a bad path fails now, and parallel workers can append to it.
if [[ -n "$TIME_LOG" ]]; then
  mkdir -p "$(dirname "$TIME_LOG")" 2>/dev/null || true
  if ! : > "$TIME_LOG"; then
    echo "Error: cannot write --time-log file: $TIME_LOG" >&2
    exit 1
  fi
fi

# Copernicus product directories under $SRC.
NRT_AR_DIR="INSITU_ARC_PHYBGCWAV_DISCRETE_MYNRT_013_031"
NRT_BO_DIR="INSITU_BAL_PHYBGCWAV_DISCRETE_MYNRT_013_032"
NRT_MO_DIR="INSITU_MED_PHYBGCWAV_DISCRETE_MYNRT_013_035"
CORA="INSITU_GLO_PHY_TS_DISCRETE_MY_013_001/cmems_obs-ins_glo_phy-temp-sal_my_cora_irr_202511"

REGIONS=(arctic baltic mediterranean)

# ---- Logging -------------------------------------------------------------
# Announce each step (timestamped, to stderr) so the currently running process
# is visible.

# Each parallel worker sets REGION so its lines are tagged "[region]".
log() {
  local p=""
  [[ -n "${REGION:-}" ]] && p="[$REGION] "
  printf '[%s] %s%s\n' "$(date '+%H:%M:%S')" "$p" "$*" >&2
}

# Emit one timing line, routed by --time-log: to that file when given (so the
# screen keeps only normal progress), otherwise to the log stream (stderr). The
# file path mirrors log()'s "[time] [region] ..." format; a short single-line
# append is atomic, so parallel workers do not interleave mid-line.
timing_log() {  # <message>
  if [[ -z "$TIME_LOG" ]]; then log "$*"; return; fi
  local p=""
  [[ -n "${REGION:-}" ]] && p="[$REGION] "
  printf '[%s] %s%s\n' "$(date '+%H:%M:%S')" "$p" "$*" >> "$TIME_LOG"
}

# When --time is on, run <cmd...> under GNU time and log its wall-clock seconds and
# peak resident memory; otherwise run <cmd...> unchanged. Each call captures time's
# own output in a private temp file, so it is safe under parallel workers. The
# command's exit status is preserved (propagated to the set -e caller).
measure() {  # <label> <cmd...>
  local label="$1"; shift
  if [[ "$TIMING" != 1 ]]; then
    "$@"
    return
  fi
  local tf rc=0 es rss cpu
  tf=$(mktemp)
  "$TIME_BIN" -o "$tf" -f '%e %M %P' -- "$@" || rc=$?
  if [[ "$rc" -eq 0 ]] && read -r es rss cpu < "$tf"; then
    timing_log "timed $label: ${es}s, $(( (rss + 1023) / 1024 )) MiB peak RSS, $cpu CPU"
  fi
  rm -f "$tf"
  return "$rc"
}

# Print the resolved configuration, then ask for confirmation unless -y/--yes was
# given. In a non-interactive shell without -y there is nothing to read, so abort
# with a hint rather than hang.
show_config() {  # <cmd> <region...>
  local cmd="$1"; shift
  local -a rs=("$@")
  local nunits=$(( ${#rs[@]} * ${#PRODUCTS[@]} ))
  local mode
  case "$PARALLEL" in
    none)   mode="sequential" ;;
    region) [[ ${#rs[@]} -gt 1 ]] && mode="parallel (per region)" || mode="sequential" ;;
    unit)   [[ $nunits -gt 1 ]] && mode="parallel (per unit)" || mode="sequential" ;;
  esac
  local timing_desc=off
  if [[ "$TIMING" == 1 ]]; then
    timing_desc="on ($TIME_BIN)"
    if [[ -n "$TIME_LOG" ]]; then timing_desc="$timing_desc -> $TIME_LOG"; fi
  fi
  {
    echo "Configuration:"
    echo "  command : $cmd"
    echo "  regions : ${rs[*]}"
    echo "  units   : $nunits"
    echo "  threads : $THREADS"
    echo "  src     : $SRC"
    echo "  out     : $OUT"
    echo "  report  : $REPORT"
    echo "  chunk   : ${CHUNK_ROWS:-default}"
    echo "  mode    : $mode"
    echo "  timing  : $timing_desc"
    if [[ "$cmd" == sweep ]]; then
      local nset; nset=$(sweep_settings | wc -l)
      if [[ "$FULL_SWEEP" == 1 ]]; then
        echo "  sweep   : full, $nset settings per product, up to $(( nset * nunits )) merges (units without data are skipped)"
        echo ""
        echo "WARNING: a full sweep is slow. Each setting is a full merge of the product,"
        echo "so this takes about $nset times as long as the merge in \`process\`: hours,"
        echo "and possibly days for the large products (Mediterranean GL and CORA)."
        echo "Without --full-sweep, sweep reads the merge's measures and takes seconds."
      else
        echo "  sweep   : from the merge's measures, $nset settings per product (seconds)"
      fi
    fi
    echo "Run with -h/--help to see all options."
  } >&2
}

confirm() {
  [[ "$ASSUME_YES" == 1 ]] && return 0
  if [[ ! -t 0 ]]; then
    log "non-interactive shell: pass -y/--yes to proceed without confirmation."
    return 1
  fi
  local reply
  read -r -p "Proceed? [y/N] " reply
  [[ "$reply" == [yY] || "$reply" == [yY][eE][sS] ]]
}

# ---- Reusable ctddump steps ----------------------------------------------
# Each creates its output location so a fresh run works from scratch.

convert() {  # <format> <src_dir> <out_dir>
  mkdir -p "$3"
  log "convert $1: $2 -> $3"
  measure "convert $1" ctddump batch convert "$1" --threads "$THREADS" --output "$3" "$2"
}

merge() {  # <src_dir> <out_file> -- also writes the upcast reports (casts whose upcast was dropped)
  local stem; stem=$(basename "$2" .parquet)
  mkdir -p "$(dirname "$2")" "$REPORT/convert/upcast"
  log "merge: $1 -> $2 (upcasts: $REPORT/convert/upcast/$stem.*.tsv)"
  measure "merge ${2##*/}" ctddump concat convert --threads "$THREADS" \
    --upcast-report "$REPORT/convert/upcast/$stem" "$1" "$2"
}

header_nrt() {  # <pattern> <src_dir> <out_dir>
  mkdir -p "$3"
  log "header nrt ($1): $2 -> $3"
  measure "header ${3##*/}" ctddump batch header nrt --threads "$THREADS" --pattern "$1" --output "$3" "$2"
}

header_cora() {  # <src_dir> <out_dir>
  mkdir -p "$2"
  log "header cora: $1 -> $2"
  measure "header ${2##*/}" ctddump batch header cora --threads "$THREADS" --output "$2" "$1"
}

merge_hdr() {  # <src_dir> <out_file>
  mkdir -p "$(dirname "$2")"
  log "merge header: $1 -> $2"
  measure "merge header ${2##*/}" ctddump concat header "$1" "$2"
}

report_parquet() {  # <src_file> <out_tsv> -- platform-level summary of a merged Parquet
  [[ -f "$1" ]] || { log "skip report parquet (missing $1)"; return 0; }
  mkdir -p "$(dirname "$2")"
  log "report parquet: $1 -> $2"
  measure "report ${2##*/}" ctddump report parquet --level platform "$1" "$2"
}

report_checkpres() {  # <src_dir> <out_prefix> -- pressure order of the per-file Parquet
  [[ -d "$1" ]] || { log "skip checkpres (missing $1)"; return 0; }
  mkdir -p "$(dirname "$2")"
  log "checkpres: $1 -> $2.*.tsv"
  measure "checkpres ${2##*/}" ctddump checkpres --threads "$THREADS" "$1" "$2"
}

report_yaml() {  # <src_file> <out_tsv> -- summary of a merged header YAML
  [[ -f "$1" ]] || { log "skip report yaml (missing $1)"; return 0; }
  mkdir -p "$(dirname "$2")"
  log "report yaml: $1 -> $2"
  measure "report ${2##*/}" ctddump report yaml "$1" "$2"
}

# ---- Per-unit pipeline ---------------------------------------------------
# The work of a region splits into three independent products (units), each with
# its own output sub-directory, so they can run in parallel:
#   regional  the region's own NRT product (AR / BO / MO)
#   gl        the Global (GL) NRT product
#   cora      the CORA product
PRODUCTS=(regional gl cora)

# Per-region constants: "<code> <nrt_dir> <cora_subdir>". Note the CORA sub-dir
# for the Mediterranean is "mediterrane" (as published), not "mediterranean".
region_meta() {  # <region>
  case "$1" in
    arctic)        echo "ar $NRT_AR_DIR arctic" ;;
    baltic)        echo "bo $NRT_BO_DIR baltic" ;;
    mediterranean) echo "mo $NRT_MO_DIR mediterrane" ;;
  esac
}

# Convert + merge Parquet and export + merge headers for one (region, product).
# Copernicus does not yet publish the Global (GL) product for the Baltic, so the
# baltic/gl unit currently matches no files: the tools write nothing and the
# downstream scripts skip the missing nrt_bo_gl outputs, activating automatically
# once the GL data becomes available.
process_unit() {  # <region> <product: regional|gl|cora>
  local r="$1" prod="$2" rc nrtdir corasub
  read -r rc nrtdir corasub <<<"$(region_meta "$r")"
  local P="$OUT/convert" H="$OUT/header"
  local nrt="$SRC/$nrtdir" cora="$SRC/$CORA/$corasub"
  case "$prod" in
    regional)
      local rcu; rcu=$(printf '%s' "$rc" | tr '[:lower:]' '[:upper:]')
      convert    "nrt_$rc"          "$SRC" "$P/$rc/$rc"
      merge      "$P/$rc/$rc"              "$P/nrt_${rc}_${rc}.parquet"
      header_nrt "${rcu}_PR_CT_*.nc" "$nrt" "$H/$rc/$rc"
      merge_hdr  "$H/$rc/$rc"              "$H/nrt_${rc}_${rc}.yaml"
      ;;
    gl)
      convert    nrt_gl          "$nrt" "$P/$rc/gl"
      merge      "$P/$rc/gl"             "$P/nrt_${rc}_gl.parquet"
      header_nrt "GL_PR_CT_*.nc" "$nrt" "$H/$rc/gl"
      merge_hdr  "$H/$rc/gl"             "$H/nrt_${rc}_gl.yaml"
      ;;
    cora)
      convert     cora          "$cora" "$P/$rc/cora"
      merge       "$P/$rc/cora"          "$P/cora_${rc}.parquet"
      header_cora "$cora"                "$H/$rc/cora"
      merge_hdr   "$H/$rc/cora"          "$H/cora_${rc}.yaml"
      ;;
  esac
}

# ---- Per-unit reports (summaries of the merged outputs) ------------------
# Parquet reports use the platform level. Parquet-data summaries land in
# $REPORT/convert/ and header (YAML) summaries in $REPORT/header/, each named
# after its source with a .parquet.tsv / .yaml.tsv suffix. The pressure-order
# check reads the per-file Parquet the merge was built from (the merge sorts by
# pressure, so the merged file cannot show it) and writes
# $REPORT/convert/checkpres/<stem>.{profiles,platforms,summary}.tsv. (The merge
# itself writes $REPORT/convert/upcast/<stem>.{profiles,platforms,summary}.tsv:
# the full casts whose upcast it dropped.)
# (clean_data.sh writes its reports under $REPORT/clean/, dedup_data.sh under
# $REPORT/dedup/.)

report_unit() {  # <region> <product: regional|gl|cora>
  local r="$1" prod="$2" rc _nrtdir _corasub
  read -r rc _nrtdir _corasub <<<"$(region_meta "$r")"
  local P="$OUT/convert" H="$OUT/header" RC="$REPORT/convert" RH="$REPORT/header"
  local stem sub
  case "$prod" in
    regional) stem="nrt_${rc}_${rc}"; sub="$rc" ;;
    gl)       stem="nrt_${rc}_gl";    sub=gl ;;
    cora)     stem="cora_${rc}";      sub=cora ;;
  esac
  report_parquet "$P/$stem.parquet" "$RC/$stem.parquet.tsv"
  report_yaml    "$H/$stem.yaml"    "$RH/$stem.yaml.tsv"
  report_checkpres "$P/$rc/$sub"    "$RC/checkpres/$stem"
}

merge_unit() {  # <region> <product: regional|gl|cora> -- merge only, from existing per-file Parquet
  local r="$1" prod="$2" rc _nrtdir _corasub
  read -r rc _nrtdir _corasub <<<"$(region_meta "$r")"
  local P="$OUT/convert" sub out
  case "$prod" in
    regional) sub="$rc"; out="$P/nrt_${rc}_${rc}.parquet" ;;
    gl)       sub=gl;    out="$P/nrt_${rc}_gl.parquet" ;;
    cora)     sub=cora;  out="$P/cora_${rc}.parquet" ;;
  esac
  [[ -d "$P/$rc/$sub" ]] || { log "skip merge (missing $P/$rc/$sub)"; return 0; }
  merge "$P/$rc/$sub" "$out"
}

# ---- Upcast settings sweep (sweep command) --------------------------------
# Decide the unit's upcasts again at the defaults and with one setting changed
# at a time, from the measures its merge wrote (ctddump concat upcast-recount).
# With --full-sweep, merge the per-file Parquet again for each setting instead,
# keeping only the upcast reports; the merged Parquet goes to a temp file beside
# the real one and is removed. Both write the same reports. report upcast and
# report upcast-plots pick them up from $REPORT/convert/upcast/sweep/.
sweep_settings() {  # -> "levels rise dbar" lines: the defaults, then one change each
  local L="$SWEEP_DEFAULT_LEVELS" R="$SWEEP_DEFAULT_RISE" D="$SWEEP_DEFAULT_DBAR" v
  echo "$L $R $D"
  for v in $SWEEP_LEVELS; do [[ "$v" == "$L" ]] || echo "$v $R $D"; done
  for v in $SWEEP_RISES;  do [[ "$v" == "$R" ]] || echo "$L $v $D"; done
  for v in $SWEEP_DBARS;  do [[ "$v" == "$D" ]] || echo "$L $R $v"; done
}

sweep_unit() {  # <region> <product: regional|gl|cora>
  local r="$1" prod="$2" rc _nrtdir _corasub
  read -r rc _nrtdir _corasub <<<"$(region_meta "$r")"
  local P="$OUT/convert" stem sub
  case "$prod" in
    regional) stem="nrt_${rc}_${rc}"; sub="$rc" ;;
    gl)       stem="nrt_${rc}_gl";    sub=gl ;;
    cora)     stem="cora_${rc}";      sub=cora ;;
  esac
  local measures="$REPORT/convert/upcast/$stem.measures.tsv"
  if [[ "$FULL_SWEEP" != 1 ]]; then
    if [[ ! -f "$measures" ]]; then
      [[ -d "$P/$rc/$sub" ]] || { log "skip sweep $stem (no $measures, no $P/$rc/$sub)"; return 0; }
      log "sweep $stem: $measures not found; run \`merge\` first (or pass --full-sweep)"
      return 1
    fi
  else
    [[ -d "$P/$rc/$sub" ]] || { log "skip sweep $stem (missing $P/$rc/$sub)"; return 0; }
  fi
  local tmp="$P/.sweep-$stem.parquet" l f d pre
  while read -r l f d; do
    pre="$REPORT/convert/upcast/sweep/L${l}_R${f}_D${d}/$stem"
    mkdir -p "$(dirname "$pre")"
    log "sweep $stem: levels $l, rise $f, floor $d dbar"
    if [[ "$FULL_SWEEP" == 1 ]]; then
      measure "sweep $stem L$l R$f D$d" ctddump concat convert --threads "$THREADS" \
        --min-upcast-levels "$l" --min-upcast-rise "$f" --min-upcast-dbar "$d" \
        --upcast-report "$pre" "$P/$rc/$sub" "$tmp"
      rm -f "$tmp"
    else
      ctddump concat upcast-recount \
        --min-upcast-levels "$l" --min-upcast-rise "$f" --min-upcast-dbar "$d" \
        "$measures" "$pre" || return 1
    fi
  done < <(sweep_settings)
}

# ---- Dispatch ------------------------------------------------------------

is_region() {
  local r
  for r in "${REGIONS[@]}"; do [[ "$r" == "$1" ]] && return 0; done
  return 1
}

# Run <cmd> for one (region, product) unit.
run_unit() {  # <cmd> <region> <product>
  local cmd="$1" r="$2" p="$3"
  case "$cmd" in
    process) process_unit "$r" "$p" ;;
    report)  report_unit "$r" "$p" ;;
    all)     process_unit "$r" "$p"; report_unit "$r" "$p" ;;
    sweep)   sweep_unit "$r" "$p" ;;
    merge)   merge_unit "$r" "$p" ;;
  esac
}

# Run <cmd> for every product of <region>, in order.
run_region() {  # <cmd> <region>
  local cmd="$1" r="$2" p
  for p in "${PRODUCTS[@]}"; do run_unit "$cmd" "$r" "$p"; done
}

# Run <cmd> across all units of the selected regions, honoring $PARALLEL:
#   unit   (default) — one background worker per (region, product) unit
#   region           — one background worker per region (its products run in order)
#   none             — everything sequentially, on the main shell
# Each worker detaches stdin and tags its log lines with its region. Worker
# failures are collected; exit is non-zero if any unit failed.
run_all() {  # <cmd> <region...>
  local cmd="$1"; shift
  local -a regions=("$@")

  # Build the (region, product) unit list.
  local -a jr=() jp=()
  local r p
  for r in "${regions[@]}"; do
    for p in "${PRODUCTS[@]}"; do jr+=("$r"); jp+=("$p"); done
  done

  # Sequential, or nothing worth parallelizing.
  if [[ "$PARALLEL" == none || ${#jr[@]} -le 1 ]]; then
    for r in "${regions[@]}"; do
      log "===== $cmd: $r ====="
      run_region "$cmd" "$r"
    done
    return 0
  fi

  local -a pids=() labels=()
  local i
  if [[ "$PARALLEL" == region ]]; then
    log "starting ${#regions[@]} regions in parallel (--sequential to disable)"
    for r in "${regions[@]}"; do
      ( REGION="$r"; run_region "$cmd" "$r" ) </dev/null &
      pids+=("$!"); labels+=("$r")
    done
  else  # unit (default)
    log "starting ${#jr[@]} units in parallel (--by-region or --sequential to change)"
    for i in "${!jr[@]}"; do
      ( REGION="${jr[$i]}"; run_unit "$cmd" "${jr[$i]}" "${jp[$i]}" ) </dev/null &
      pids+=("$!"); labels+=("${jr[$i]}/${jp[$i]}")
    done
  fi

  local fail=0
  for i in "${!pids[@]}"; do
    if ! wait "${pids[$i]}"; then
      log "'${labels[$i]}' FAILED"; fail=1
    fi
  done
  return "$fail"
}

main() {
  local cmd="${1:-all}"
  [[ $# -gt 0 ]] && shift

  case "$cmd" in
    -h|--help|help) usage; return 0 ;;
    process|report|all|merge|sweep) ;;
    *) echo "Unknown command: $cmd" >&2; usage; return 1 ;;
  esac

  # Remaining args are regions; default to all, and "all" is an alias.
  local -a regions=("$@")
  if [[ ${#regions[@]} -eq 0 || "${regions[0]}" == "all" ]]; then
    regions=("${REGIONS[@]}")
  fi
  for r in "${regions[@]}"; do
    is_region "$r" || { echo "Unknown region: $r" >&2; usage; return 1; }
  done

  show_config "$cmd" "${regions[@]}"
  confirm || { log "aborted."; return 1; }

  run_all "$cmd" "${regions[@]}" || { log "one or more units failed."; return 1; }
  log "done."
}

main ${ARGS[@]+"${ARGS[@]}"}
