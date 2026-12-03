#!/usr/bin/env bash
# runall.sh BIN TAG: markpass on every local product, reports into rep_TAG/
set -euo pipefail
B=$1; T=$2; mkdir -p rep_$T out_$T
for s in nrt_mo_mo nrt_bo_bo cora_bo nrt_ar_ar nrt_mo_gl cora_mo nrt_ar_gl cora_ar; do
  /usr/bin/time -f "$s %e s %M KB" $B markpass $EXTRA --pass-report rep_$T/$s in/$s.parquet out_$T/$s.parquet 2>&1 | grep -v "not marked by markpres"
  rm -f out_$T/$s.parquet
done
